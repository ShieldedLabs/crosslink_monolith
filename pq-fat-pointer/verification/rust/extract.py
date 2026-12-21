"""Reproduce the roster model and emit path-independent extraction evidence."""

import argparse
import difflib
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tempfile
import tomllib


def run(*args, **kwargs):
    subprocess.run(args, check=True, **kwargs)


def output(*args, **kwargs):
    return subprocess.check_output(args, text=True, **kwargs).strip()


def require(ok, reason):
    if not ok:
        raise SystemExit(reason)


def digest(path):
    with Path(path).open('rb') as f:
        return hashlib.file_digest(f, 'sha256').hexdigest()


def check_backend(pins):
    """Also used when checking the Lean model without installing Rust tools."""
    root = Path('proofs')
    config = tomllib.loads((root / 'lakefile.toml').read_text())
    packages = json.loads((root / 'lake-manifest.json').read_text())['packages']
    for deps in (config['require'], packages):
        actual = [p['rev'] for p in deps if p['name'] == 'aeneas']
        require(actual == [pins['aeneas']], 'Lean backend and Aeneas extraction revisions differ')
    for package in packages:
        folder = root / '.lake/packages' / package['name']
        rev = output('git', 'rev-parse', 'HEAD', cwd=folder)
        require(rev == package['rev'], f'Wrong Lean dependency revision in {folder}')
        run('git', 'diff', '--exit-code', '--quiet', 'HEAD', '--', cwd=folder)
    backend = root / '.lake/packages/aeneas'
    require((backend / 'charon-pin').read_text().splitlines()[-1] == pins['charon'],
            'Aeneas requires a different Charon revision')
    for folder in (root, backend / 'backends/lean'):
        require((folder / 'lean-toolchain').read_text().strip() == pins['lean'],
                f'Wrong Lean toolchain in {folder}')


def verify_tools(cfg, tmp, install):
    pins, hashes = cfg['pins'], cfg['sha256']
    release, nightly = pins['release'], pins['nightly']
    require(platform.system() == 'Linux' and platform.machine() == 'x86_64',
            'The pinned extraction binaries require x86-64 Linux. Use check.sh --model-only elsewhere.')
    require(release.endswith('-' + pins['aeneas'][:7]), 'Aeneas release and source revision differ')
    home = Path(os.getenv('ROSTER_TOOL_HOME', Path.cwd() / '.toolchain'))
    require(home.is_absolute(), 'ROSTER_TOOL_HOME must be absolute')
    binaries = home / 'dist'
    os.environ.update(RUSTUP_HOME=str(home / 'rustup'), RUSTUP_TOOLCHAIN=nightly)
    if install:
        binaries.mkdir(parents=True, exist_ok=True)
        archive = tmp / 'tools.tgz'
        url = f'https://github.com/AeneasVerif/aeneas/releases/download/{release}/aeneas-linux-x86_64.tar.gz'
        run('curl', '-fsSL', '--retry', '3', '-o', archive, url)
        require(digest(archive) == hashes['archive'], 'Wrong Aeneas archive digest')
        run('tar', 'xzf', archive, '-C', binaries, 'aeneas', 'charon', 'charon-driver')
        run('rustup', 'toolchain', 'install', nightly, '--profile', 'minimal', '--no-self-update',
            '-c', 'rustc-dev', '-c', 'rust-src', '-c', 'llvm-tools')
    require(binaries.is_dir() and (home / 'rustup/toolchains').is_dir(),
            'Run ./extract.sh --install before regenerating the model')
    for name in ('aeneas', 'charon', 'charon-driver'):
        require(digest(binaries / name) == hashes[name], f'Wrong binary digest for {name}')
    os.environ['PATH'] = f"{binaries}:{os.environ['PATH']}"
    require(output('aeneas', '-version') == f'aeneas {release}', 'Wrong Aeneas release')
    require(output('charon', 'version').endswith(f"({pins['charon']})"), 'Wrong Charon revision')
    require(output('charon', 'toolchain-version') == nightly, 'Wrong Charon toolchain')
    require(output('charon', 'toolchain-path') == output('rustc', '--print', 'sysroot'),
            'Charon and rustc are using different sysroots')
    for tool in ('cargo', 'rustc'):
        version = output(tool, '-vV').splitlines()
        require(f"commit-hash: {pins[tool]}" in version, f'Wrong {tool} revision')
        require(f"host: {cfg['target']['triple']}" in version, f'Wrong {tool} host')
        print(version[0], flush=True)
    print(f"Aeneas {release}, Charon {pins['charon']}", flush=True)


def cargo_inputs(cfg, cargo, rust):
    """Validate the actual resolved graph and target settings of the Cargo build."""
    manifest = tomllib.loads(Path('Cargo.toml').read_text())
    require(set(manifest) == {'package', 'lib', 'profile'}
            and set(manifest['package']) == {'name', 'edition', 'version', 'publish'}
            and manifest['lib'] == {'name': cfg['crate']['lib']}
            and manifest['profile'] == {'release': {'overflow-checks': True}}
            and not Path('build.rs').exists()
            and list(Path('src').rglob('*.rs')) == [Path('src/lib.rs')],
            'Review changed crate root, features, dependencies, build scripts or profile')
    graph = json.loads(output('cargo', 'metadata', '--locked', '--offline',
                              '--format-version=1', '--filter-platform', cfg['target']['triple']))
    require(len(graph['packages']) == len(graph['resolve']['nodes']) == 1,
            'The standalone extraction requires a single dependency-free package')
    pkg, node = graph['packages'][0], graph['resolve']['nodes'][0]
    lib, = [t for t in pkg['targets'] if t['kind'] == ['lib']]
    require(Path(lib['src_path']).resolve() == Path('src/lib.rs').resolve()
            and node['id'] == pkg['id'] == graph['resolve']['root']
            and not (pkg['dependencies'] or pkg['features'] or node['deps'] or node['features']),
            'Unexpected resolved source, Cargo dependencies or features')
    actual = dict(name=pkg['name'], lib=lib['name'], edition=lib['edition'],
                  features=node['features'], dependencies=node['deps'])
    require(actual == cfg['crate'], 'Resolved Cargo inputs differ from extraction.toml')
    direct = sorted(output('rustc', *rust, '--print', 'cfg').splitlines())
    effective = sorted(output('cargo', 'rustc', *cargo, '--lib', '--', '--print', 'cfg').splitlines())
    if direct != effective:
        delta = '\n'.join(difflib.unified_diff(direct, effective, 'direct', 'cargo', lineterm=''))
        raise SystemExit(f'Cargo release cfg and direct Rust cfg differ\n{delta}')
    features = sorted(json.loads(v.split('=', 1)[1]) for v in effective if v.startswith('target_feature='))
    require(features == cfg['target']['features'], 'Unexpected CPU features')
    for key in ('pointer_width', 'endian'):
        require(f'target_{key}="{cfg["target"][key]}"' in effective, f'Unexpected target {key}')
    require('overflow_checks' in effective and 'debug_assertions' not in effective,
            'Expected release arithmetic checks with debug assertions disabled')
    return effective


def build_example(cfg, cargo):
    """Check the release artifacts that back the CLI used by the agreement tests."""
    report = output('cargo', 'build', *cargo, '--example', 'roster',
                    '--message-format=json-render-diagnostics')
    artifacts = [r for r in map(json.loads, report.splitlines()) if r['reason'] == 'compiler-artifact']
    require(sorted(r['target']['name'] for r in artifacts) == sorted([cfg['crate']['lib'], 'roster']),
            'Expected only the pilot library and the agreement CLI')
    for r in artifacts:
        profile = r['profile']
        require(not r['features'] and not profile['test'] and profile['overflow_checks']
                and not profile['debug_assertions'] and 'opt-level=' + profile['opt_level'] in cfg['flags']['rustc'],
                'Unexpected Cargo release profile or feature set')
    binary, = [r['executable'] for r in artifacts if r['target']['kind'] == ['example']]
    dest = Path('target/release/examples')
    dest.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=dest) as staging:
        staged = Path(staging) / 'roster'
        shutil.copy2(binary, staged)
        staged.replace(dest / 'roster')


def extract(cfg, tmp, args):
    for key in ('RUSTC', 'RUSTC_WRAPPER', 'RUSTC_WORKSPACE_WRAPPER', 'CARGO_BUILD_TARGET'):
        os.environ.pop(key, None)
    triple = cfg['target']['triple']
    flags = cfg['flags']
    crate = cfg['crate']
    cargo = ['--locked', '--offline', '--release', '--target-dir', tmp / 'target', '--target', triple]
    rust = ['--crate-type', 'lib', '--crate-name', crate['lib'], '--edition', crate['edition'],
            '--target', triple, *flags['rustc']]
    effective = cargo_inputs(cfg, cargo, rust)
    # Ask the pinned compiler for actual inputs, including paths outside src/
    # and compile-time environments. Avoid printing any environment values.
    source = [*rust, 'src/lib.rs']
    require(output('rustc', *source, '--emit=dep-info=-') == 'src/lib.rs:',
            'Unexpected Rust source, include or compile-time environment dependency')
    llbc = tmp / 'rust_roster.llbc'
    run('charon', 'rustc', *flags['charon'], '--dest-file', llbc, '--', *source)
    run('aeneas', *flags['aeneas'], '-dest', tmp, llbc)
    model = Path('proofs/RustRoster.lean')
    if args.write:
        shutil.copyfile(tmp / model.name, model)
        return
    run('diff', '-u', model, tmp / model.name)
    run('cargo', 'test', *cargo, '--all-targets')
    build_example(cfg, cargo)
    inputs = ['extraction.toml', 'extract.sh', 'extract.py', 'check.sh', 'Cargo.toml', 'Cargo.lock',
              'src/lib.rs', 'examples/roster.rs', 'tests/prefix.rs', str(model),
              'proofs/lean-toolchain', 'proofs/lakefile.toml', 'proofs/lake-manifest.json']
    evidence = dict(profile=cfg, release_cfg=effective, files={p: digest(p) for p in inputs})
    data = json.dumps(evidence, sort_keys=True, indent=2) + '\n'
    if args.evidence:
        with args.evidence.open('x') as f:
            f.write(data)
    print('Extraction evidence SHA-256', hashlib.sha256(data.encode()).hexdigest())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    action = parser.add_mutually_exclusive_group()
    for flag in ('install', 'check', 'write', 'backend'):
        action.add_argument('--' + flag, action='store_true')
    parser.add_argument('--evidence', type=Path)
    args = parser.parse_args()
    if args.evidence and not args.check:
        parser.error('--evidence requires --check')
    cfg = tomllib.loads(Path('extraction.toml').read_text())
    require(cfg['schema'] == 1, 'Unsupported extraction profile version')
    if args.backend:
        check_backend(cfg['pins'])
        return
    with tempfile.TemporaryDirectory() as work:
        tmp = Path(work)
        verify_tools(cfg, tmp, args.install)
        if not args.install:
            extract(cfg, tmp, args)


if __name__ == '__main__':
    try:
        main()
    except (OSError, subprocess.CalledProcessError) as exc:
        raise SystemExit(str(exc)) from exc
