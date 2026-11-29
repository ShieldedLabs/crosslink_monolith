#!/usr/bin/env python3
"""Private neutral process/lock fixtures; never starts a verifier or shared lock."""
import fcntl
import os
from pathlib import Path
import runpy
import signal
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parent
RUNNER = runpy.run_path(str(ROOT / 'retention_combined_followup_run.py'))
STOP, LIVE = RUNNER['stop'], RUNNER['live_group']

class OwnedCleanup(unittest.TestCase):
    def test_live_launcher(self):
        process = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(60)'], start_new_session=True)
        try:
            result = STOP(process)
            self.assertEqual(result['remaining_live'], [])
            self.assertEqual(LIVE(process.pid), [])
            self.assertEqual(process.returncode, -signal.SIGTERM)
        finally:
            STOP(process)

    def test_descendant_outlives_successful_launcher(self):
        code = 'import subprocess,sys; p=subprocess.Popen([sys.executable,"-c","import time; time.sleep(60)"]); print(p.pid,flush=True)'
        process = subprocess.Popen([sys.executable, '-c', code], start_new_session=True, stdout=subprocess.PIPE, text=True)
        try:
            child = int(process.stdout.readline())
            process.wait(timeout=5)
            self.assertEqual(process.returncode, 0)
            self.assertIn(child, LIVE(process.pid))
            result = STOP(process)
            self.assertEqual(result['remaining_live'], [])
            self.assertIn('SIGTERM', result['signals'])
            self.assertNotIn(child, LIVE(process.pid))
        finally:
            STOP(process)
            process.stdout.close()

    def test_term_resistant_group_is_boundedly_killed(self):
        code = 'import signal,time; signal.signal(signal.SIGTERM,signal.SIG_IGN); print("ready",flush=True); time.sleep(60)'
        process = subprocess.Popen([sys.executable, '-c', code], start_new_session=True, stdout=subprocess.PIPE, text=True)
        try:
            self.assertEqual(process.stdout.readline().strip(), 'ready')
            result = STOP(process)
            self.assertEqual(result['remaining_live'], [])
            self.assertEqual(result['signals'], ['SIGTERM', 'SIGKILL'])
            self.assertEqual(process.returncode, -signal.SIGKILL)
        finally:
            STOP(process)
            process.stdout.close()

    def test_duplicated_admission_survives_context_and_releases_after_cleanup(self):
        code = '''import fcntl,sys
with open(sys.argv[1]) as lock:
 try: fcntl.flock(lock,fcntl.LOCK_EX|fcntl.LOCK_NB)
 except BlockingIOError: sys.exit(73)
'''
        with tempfile.TemporaryDirectory(prefix='retention-lock-test-', dir=ROOT) as directory:
            path = Path(directory) / 'private.lock'
            path.touch()
            with path.open() as lock:
                fcntl.flock(lock, fcntl.LOCK_SH)
                held = os.dup(lock.fileno())
            try:
                self.assertEqual(subprocess.run([sys.executable, '-c', code, str(path)]).returncode, 73)
            finally:
                os.close(held)
            self.assertEqual(subprocess.run([sys.executable, '-c', code, str(path)]).returncode, 0)

    def test_sigterm_cleans_private_neutral_server_and_client(self):
        import json
        import socket
        import time
        with tempfile.TemporaryDirectory(prefix='retention-signal-test-', dir=ROOT) as directory:
            root = Path(directory)
            (root / 'bin').mkdir()
            (root / 'lib').mkdir()
            (root / 'results/followup-retention-20261129').mkdir(parents=True)
            for filename in ['retention.qnt', 'retention_combined_direct_full.qnt', 'retention_combined_direct_small.qnt', 'retention_combined_followup_run.py', 'lib/apalache.jar', 'private.lock']:
                (root / filename).write_text('neutral fixture\n')
            server = root / 'bin/apalache'
            server.write_text(f'#!{sys.executable}\nimport os,socket,sys,time\nfrom pathlib import Path\nPath({str(root / "server.pid")!r}).write_text(str(os.getpid()))\ns=socket.socket();s.bind(("127.0.0.1",int(sys.argv[-1].split("=")[1])));s.listen();time.sleep(60)\n')
            client = root / 'quint'
            client.write_text(f'#!{sys.executable}\nimport os,time\nfrom pathlib import Path\nPath({str(root / "client.pid")!r}).write_text(str(os.getpid()))\nprint("ready",flush=True);time.sleep(60)\n')
            server.chmod(0o700)
            client.chmod(0o700)
            with socket.socket() as probe:
                probe.bind(('127.0.0.1', 0))
                port = probe.getsockname()[1]
            code = f'''import runpy,sys,builtins,os
from pathlib import Path
context=runpy.run_path({str(ROOT / 'retention_combined_followup_run.py')!r})
g=context['main'].__globals__
root=Path({str(root)!r});g.update(ROOT=root,A=root/'bin/apalache',Q=root/'quint',PORT={port})
original=builtins.open
def private_open(path,*args,**kwargs):
 if os.fspath(path)=='/home/sam/.cache/serenum_release/memory-perf.lock': path=root/'private.lock'
 return original(path,*args,**kwargs)
builtins.open=private_open
sys.argv=['neutral-runner','signal-test','--seconds','60']
raise SystemExit(context['main']())
'''
            worker = subprocess.Popen([sys.executable, '-c', code], start_new_session=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
            try:
                out = root / 'results/followup-retention-20261129/signal-test'
                deadline = time.monotonic() + 10
                while not (root / 'client.pid').exists():
                    if worker.poll() is not None or time.monotonic() > deadline:
                        self.fail('neutral runner failed readiness: ' + worker.communicate(timeout=2)[1])
                    time.sleep(0.05)
                worker.terminate()
                stdout, stderr = worker.communicate(timeout=10)
                self.assertEqual(worker.returncode, 1, stdout + stderr)
                result = json.loads((out / 'result.json').read_text())
                self.assertEqual(result['outcome'], 'INTERRUPTED')
                self.assertTrue(all(not item['remaining_live'] and item['leader_exit'] is not None for item in result['cleanup']))
                for name in ['server.pid', 'client.pid']:
                    self.assertEqual(LIVE(int((root / name).read_text())), [])
            finally:
                STOP(worker)
                for name in ['server.pid', 'client.pid']:
                    if (root / name).exists():
                        group = int((root / name).read_text())
                        if LIVE(group):
                            os.killpg(group, signal.SIGKILL)
                worker.stdout.close()
                worker.stderr.close()

if __name__ == '__main__':
    unittest.main(verbosity=2)
