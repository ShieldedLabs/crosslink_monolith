"""Canonicalize Cargo's selected target directory immediately before execution."""

import json
import os
from pathlib import Path
import subprocess
import sys


def canonical_command(arguments, *, cwd=None, env=None):
    """Return Cargo argv, passing unfamiliar or invalid selection syntax through."""
    original = ["cargo", *arguments]
    if not arguments or arguments[0] not in {"build", "check", "run", "test"}:
        return original
    before = arguments[1:]
    if "--" in before:
        before = before[:before.index("--")]
    if any(arg in {"-h", "--help", "-Z", "-C", "--lockfile-path"} or
           arg.startswith(("-Z", "-C", "--lockfile-path=")) for arg in before):
        return original

    forward = []
    explicit = []
    manifest = []
    target_position = None
    retained = []
    index = 1
    while index < len(arguments):
        arg = arguments[index]
        if arg == "--":
            retained.extend(arguments[index:])
            break
        option, separator, inline = arg.partition("=")
        if option in {"--target-dir", "--manifest-path", "--config"}:
            if separator:
                value = inline
                item = [arg]
            else:
                if index + 1 == len(arguments) or arguments[index + 1].startswith("-"):
                    return original
                value = arguments[index + 1]
                item = [arg, value]
                index += 1
            if not value:
                return original
            if option == "--target-dir":
                explicit.append(value)
                target_position = (len(retained), len(item))
                retained.extend(item)
            else:
                forward.extend(item)
                retained.extend(item)
                if option == "--manifest-path":
                    manifest.append(value)
        else:
            retained.append(arg)
        index += 1
    if len(explicit) > 1 or len(manifest) > 1:
        return original

    try:
        if explicit:
            selected = explicit[0]
        else:
            result = subprocess.run(
                ["cargo", "metadata", "--format-version=1", "--no-deps", "--locked",
                 "--offline", *forward],
                cwd=cwd, env=env, text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                check=True,
            )
            selected = json.loads(result.stdout)["target_directory"]
        target = Path(selected)
        if not target.is_absolute():
            target = Path(cwd or os.getcwd()) / target
        target = target.resolve(strict=True)
        if not target.is_dir():
            return original
    except (OSError, RuntimeError, ValueError, KeyError, TypeError, subprocess.CalledProcessError):
        return original
    if target_position is not None:
        start, count = target_position
        retained[start:start + count] = ["--target-dir", str(target)]
        return ["cargo", arguments[0], *retained]
    return ["cargo", arguments[0], "--target-dir", str(target), *retained]


def main():
    arguments = canonical_command(sys.argv[1:])
    os.execvp(arguments[0], arguments)


if __name__ == "__main__":
    main()
