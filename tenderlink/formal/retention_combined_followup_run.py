#!/usr/bin/env python3
"""Bounded owned-server runner, fixed port8942, no installation/global changes."""
import argparse
import datetime
import hashlib
import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import time

ROOT = Path(__file__).resolve().parent
A = Path('/home/sam/.quint/apalache-dist-0.62.4/apalache/bin/apalache-mc')
Q = ROOT / 'node_modules/.bin/quint'
PORT = 8942
LIMIT_KIB = 8 * 1024 * 1024

def utc():
    return datetime.datetime.now(datetime.timezone.utc).isoformat()

def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()

def rss_group(group):
    total = 0
    members = []
    for entry in Path('/proc').iterdir():
        if not entry.name.isdigit():
            continue
        try:
            if os.getpgid(int(entry.name)) != group:
                continue
            rss = next(int(line.split()[1]) for line in (entry / 'status').read_text().splitlines() if line.startswith('VmRSS:'))
            total += rss
            members.append({'pid': int(entry.name), 'rss_kib': rss})
        except (OSError, StopIteration, ProcessLookupError):
            pass
    return total, members

def live_group(group):
    """An owned process group may outlive its launcher; zombies are not live."""
    members = []
    for entry in Path('/proc').iterdir():
        if not entry.name.isdigit():
            continue
        try:
            fields = (entry / 'stat').read_text().rsplit(')', 1)[1].split()
            if int(fields[2]) == group and fields[0] != 'Z':
                members.append(int(entry.name))
        except (OSError, ValueError, IndexError):
            pass
    return members

def stop(process):
    # Every caller created this exact group with start_new_session=True.
    # Do not predicate descendant cleanup on the launcher's exit status.
    process.poll()
    signaled = []
    for sig, grace in [(signal.SIGTERM, 10), (signal.SIGKILL, 5)]:
        if not live_group(process.pid):
            break
        try:
            os.killpg(process.pid, sig)
            signaled.append(sig.name)
        except ProcessLookupError:
            break
        deadline = time.monotonic() + grace
        while live_group(process.pid) and time.monotonic() < deadline:
            process.poll()
            time.sleep(0.1)
    remaining = live_group(process.pid)
    try:
        process.wait(timeout=5)
    except subprocess.TimeoutExpired:
        # A live remainder is an explicit cleanup failure, not a silent pass.
        remaining = sorted(set(remaining + live_group(process.pid)))
    return dict(group=process.pid, signals=signaled, remaining_live=remaining,
                leader_exit=process.returncode)

def interrupted(signum, frame):
    raise InterruptedError(f'owned runner interrupted by signal {signum}')

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('label')
    parser.add_argument('--model', default='retention_combined_direct_small.qnt')
    parser.add_argument('--main', default='retention_combined_direct_small_monitor')
    parser.add_argument('--init', default='monitorInit')
    parser.add_argument('--step', default='monitorStep')
    parser.add_argument('--invariant', default='monitorProof')
    parser.add_argument('--max-steps', default='1')
    parser.add_argument('--seconds', type=int, default=590)
    args = parser.parse_args()
    assert '/' not in args.label and args.seconds <= 1200
    assert Path(args.model).parent == Path('.')
    out = ROOT / 'results/followup-retention-20261129' / args.label
    out.mkdir(exist_ok=False)
    env = os.environ.copy()
    env.update(JAVA_HOME='/usr/lib/jvm/java-25-openjdk', TMPDIR='/var/tmp',
               JVM_ARGS='-Xmx3g -XX:ActiveProcessorCount=2', JAVA_TOOL_OPTIONS='-XX:ActiveProcessorCount=2')
    env['PATH'] = env['JAVA_HOME'] + '/bin:' + env['PATH']
    command = [str(Q), 'verify', str(ROOT / args.model), '--main', args.main,
               '--init', args.init, '--step', args.step, '--invariant', args.invariant,
               '--max-steps', args.max_steps, '--server-endpoint', f'localhost:{PORT}', '--verbosity', '2']
    server_command = [str(A), '--out-dir=' + str(out / 'diagnostics'), 'server', f'--port={PORT}']
    metadata = dict(start=utc(), command=command, server_command=server_command,
                    environment={k: env[k] for k in ['JAVA_HOME', 'PATH', 'TMPDIR', 'JVM_ARGS', 'JAVA_TOOL_OPTIONS']},
                    seconds=args.seconds, owned_rss_limit_kib=LIMIT_KIB,
                    sha256={str(path.relative_to(ROOT)): digest(path) for path in [ROOT / args.model, ROOT / 'retention.qnt', ROOT / 'retention_combined_direct_full.qnt', ROOT / 'retention_combined_direct_small.qnt', ROOT / 'retention_combined_followup_run.py']},
                    tools={str(path): digest(path.resolve()) for path in [A, Q, A.parent.parent / 'lib/apalache.jar', Path(env['JAVA_HOME']) / 'bin/java']})
    (out / 'command.json').write_text(json.dumps(metadata, indent=2) + '\n')
    # A shared admission lock coordinates with other authorized memory work.
    server = client = None
    held_admission = None
    outcome = 'NOT_STARTED'
    old_term = signal.signal(signal.SIGTERM, interrupted)
    try:
        # Acquire the same lock in this process before launching the heavy server.
        import fcntl
        with open('/home/sam/.cache/serenum_release/memory-perf.lock') as admission:
            deadline = time.monotonic() + 120
            while True:
                try:
                    fcntl.flock(admission, fcntl.LOCK_SH | fcntl.LOCK_NB)
                    # flock's open-file description survives the with-block and
                    # remains held until both owned groups have been stopped.
                    held_admission = os.dup(admission.fileno())
                    break
                except BlockingIOError:
                    if time.monotonic() >= deadline:
                        raise TimeoutError('admission lock timeout')
                    time.sleep(1)
            with socket.socket() as probe:
                probe.bind(('127.0.0.1', PORT))
            with (out / 'server.log').open('w') as server_log, (out / 'client.log').open('w') as client_log, (out / 'resources.jsonl').open('w') as resources:
                server = subprocess.Popen(server_command, cwd=ROOT, env=env, stdout=server_log, stderr=subprocess.STDOUT, start_new_session=True)
                metadata['server_pid'] = server.pid
                ready = time.monotonic() + 30
                while True:
                    if server.poll() is not None:
                        raise RuntimeError('owned server exited before readiness')
                    with socket.socket() as probe:
                        if probe.connect_ex(('127.0.0.1', PORT)) == 0:
                            break
                    if time.monotonic() > ready:
                        raise TimeoutError('owned server readiness timeout')
                    time.sleep(0.5)
                client = subprocess.Popen(command, cwd=ROOT, env=env, stdout=client_log, stderr=subprocess.STDOUT, start_new_session=True)
                metadata['client_pid'] = client.pid
                deadline = time.monotonic() + args.seconds
                while client.poll() is None:
                    srss, smembers = rss_group(server.pid)
                    crss, cmembers = rss_group(client.pid)
                    resources.write(json.dumps(dict(time=utc(), rss_kib=srss + crss, members=smembers + cmembers)) + '\n')
                    resources.flush()
                    if srss + crss > LIMIT_KIB:
                        outcome = 'RESOURCE_STOP'
                        break
                    if time.monotonic() > deadline:
                        outcome = 'TIMEOUT'
                        break
                    time.sleep(2)
                else:
                    outcome = 'PASS' if client.returncode == 0 else 'NON_PASS'
    except (KeyboardInterrupt, InterruptedError):
        outcome = 'INTERRUPTED'
    finally:
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
        cleanup = []
        try:
            for process in [client, server]:
                if process is not None:
                    try:
                        status = stop(process)
                        cleanup.append(status)
                        if status['remaining_live'] or status['leader_exit'] is None:
                            outcome = 'CLEANUP_ERROR'
                    except Exception as error:
                        cleanup.append(dict(group=process.pid, error=repr(error)))
                        outcome = 'CLEANUP_ERROR'
        finally:
            if held_admission is not None:
                os.close(held_admission)
        metadata.update(end=utc(), outcome=outcome, client_exit=client.returncode if client else None,
                        server_exit=server.returncode if server else None, cleanup=cleanup)
        (out / 'result.json').write_text(json.dumps(metadata, indent=2) + '\n')
        print(json.dumps(metadata, indent=2), flush=True)
        signal.signal(signal.SIGTERM, old_term)
    return 0 if outcome == 'PASS' else 1

if __name__ == '__main__':
    raise SystemExit(main())
