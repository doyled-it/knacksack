import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
SCRATCH = REPO / "docs/superpowers/registry-live"
RUNNER = REPO / "scripts/registry/staging-proof.sh"
PACKAGE = "example/knacksack-registry-sample"
SHORT = PACKAGE.split("/")[1]
STUB = r"""
#!/usr/bin/env python3
import json, os, sys
from pathlib import Path

tool = Path(sys.argv[0]).name
args = sys.argv[1:]
root = Path(__file__).resolve().parent
with (root / 'calls').open('a') as out:
    out.write(json.dumps([tool, *args]) + '\n')
state_file = root / 'state'
state = json.loads(state_file.read_text()) if state_file.exists() else {}
def save(**values):
    state.update(values)
    state_file.write_text(json.dumps(state))
def refuse(message):
    print(message)
    sys.exit(1)
package = 'example/knacksack-registry-sample'
if tool == 'curl':
    path = args[-1]
    if path.endswith('/v1/health'):
        print(json.dumps({'deployment_id': 'staging', 'paused': state.get('paused', False),
                          'frozen': False, 'status': 'ok'}))
        print('HTTP', 503 if state.get('paused') else 200)
    elif path.endswith('/status'):
        if (root / 'fail').exists():
            refuse('unexpected network failure')
        print('<html>status</html>')
    elif path.endswith('/v1/publish'):
        blocked = state.get('paused') and not (root / 'wrong-pause').exists()
        print(json.dumps({'error': {'kind': 'publish_disabled' if blocked else 'invalid_request'}}))
        print('HTTP', 503 if blocked else 400)
    elif '/v1/operator/' in path:
        action = path.rsplit('/', 1)[1]
        save(**{action: True})
        print('{"status":"ok"}')
    else:
        print('{}')
elif tool == 'git':
    if 'clone' in args:
        Path(args[-1]).mkdir()
    if 'rev-parse' in args:
        print('a' * 40)
    if 'config' in args:
        print('https://github.com/' + package)
elif tool == 'gh' and args[:2] == ['run', 'list']:
    print('123')
elif tool == 'switch':
    save(paused=args[0] == 'on')
elif tool == 'registry-tools':
    if '--out' in args:
        Path(args[args.index('--out') + 1]).write_text('{}')
elif tool == 'ks':
    assert 'ACTIONS_ID_TOKEN_REQUEST_TOKEN' not in os.environ
    assert 'GH_TOKEN' not in os.environ
    assert os.environ['HOME'] != str(root)
    assert os.environ['KNACKSACK_REGISTRY_URL'].startswith('https://')
    command = next(arg for arg in args if not arg.startswith('--'))
    if command == 'search':
        print(json.dumps([] if state.get('delist') else [{'package': package}]))
    elif command == 'publish':
        print('Enter code ABCD-EFGH at https://example.org/device to authorize this registry command.')
        print('Authorization: Bearer ghp_sampleSecretValue')
        print('home:', root)
        tag = args[-1]
        if '/' in tag:
            refuse('publish tag does not match the package version')
        print(json.dumps({'action': 'published', 'key': package, 'version': tag[1:]}))
    elif command in ('yank', 'unyank'):
        save(yanked=command == 'yank')
    elif command == 'info':
        print(json.dumps({'status': 'ok', 'packages': [{'package': package,
              'delisted': bool(state.get('delist')), 'versions': [
            {'version': '0.1.0', 'yank': None},
            {'version': '0.1.1', 'yank': 'yank' if state.get('yanked') else None},
            {'version': '0.1.2', 'yank': 'malware' if state.get('malware-yank') else None},
        ]}]}))
    elif command == 'add':
        spec = args[-1]
        if state.get('yanked') and spec.endswith('0.1.1'):
            refuse('the version is yanked')
        if state.get('malware-yank') and spec.endswith('0.1.2'):
            refuse('the registry yanked this version as malware')
        if state.get('delist') and spec == 'knacksack-registry-sample':
            refuse('the only candidate is delisted')
        Path('ks.toml').write_text('[dependencies]\n')
        Path('ks.lock').write_text(spec)
    elif command == 'sync':
        if state.get('malware-yank') and '0.1.2' in Path('ks.lock').read_text():
            refuse('the registry yanked this version as malware')
        print('locked version 0.1.1 is yanked')
""".lstrip()


class StagingProof(unittest.TestCase):
    def setUp(self):
        SCRATCH.mkdir(parents=True, exist_ok=True)
        self.tmp = tempfile.TemporaryDirectory(dir=SCRATCH)
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.out = self.root / "proof.md"
        self.env = {**os.environ, "HOME": str(self.root), "GH_TOKEN": "ghp_ignoreme"}
        for override, tool in (
            ("KS_KS", "ks"),
            ("KS_CURL", "curl"),
            ("KS_GH", "gh"),
            ("KS_GIT", "git"),
            ("KS_REGISTRY_TOOLS", "registry-tools"),
            ("KS_KILL_SWITCH", "switch"),
        ):
            path = self.root / tool
            path.write_text(STUB)
            path.chmod(0o700)
            self.env[override] = str(path)
        self.env["KS_REGISTRY_ROOT_KEYS"] = "one:sample-public"
        self.env["KS_STAGING_OAUTH_CLIENT_ID"] = "sample-client"
        # The operator media must be outside the checkout. The tools are stubs.
        keys = tempfile.TemporaryDirectory()
        self.addCleanup(keys.cleanup)
        self.env["KS_OPERATOR_KEY_DIR"] = keys.name
        for operator in ("primary", "custodian"):
            for suffix in ("pub", "seed"):
                Path(keys.name, f"staging-operator-{operator}.{suffix}").touch()

    def run_proof(self, *flags, environment="staging", sample=PACKAGE):
        return subprocess.run(
            ["sh", str(RUNNER), *flags, environment, str(sample), str(self.out)],
            env=self.env,
            capture_output=True,
            text=True,
            check=False,
        )

    def calls(self):
        log = self.root / "calls"
        return (
            [json.loads(row) for row in log.read_text().splitlines()]
            if log.exists()
            else []
        )

    def test_live_order_and_redaction(self):
        result = self.run_proof()
        self.assertEqual(result.returncode, 0, result.stderr)
        transcript = self.out.read_text()
        commands = self.calls()
        actions = []
        for row in commands:
            if row[0] == "ks":
                actions.append(next(arg for arg in row[1:] if not arg.startswith("--")))
            elif row[0] == "switch":
                actions.append(row[1])
        self.assertEqual(
            actions,
            [
                "info",
                "search",
                "add",
                "lock",
                "list",
                "publish",
                "info",
                "add",
                "info",
                "yank",
                "info",
                "add",
                "sync",
                "unyank",
                "info",
                "publish",
                "info",
                "add",
                "info",
                "add",
                "sync",
                "search",
                "add",
                "on",
                "off",
                "publish",
            ],
        )
        self.assertIn(
            ["gh", "run", "watch", "123", "--repo", PACKAGE, "--exit-status"], commands
        )
        self.assertEqual(
            sum(row[:2] == ["registry-tools", "operator-sign"] for row in commands), 4
        )
        self.assertEqual(
            sum(row[:2] == ["registry-tools", "operator-assemble"] for row in commands),
            2,
        )
        self.assertIn("[exit 1]", transcript)
        self.assertIn("[redacted]", transcript)
        for secret in (
            "ABCD-EFGH",
            "ghp_sampleSecretValue",
            str(self.root),
            self.env["KS_OPERATOR_KEY_DIR"],
        ):
            self.assertNotIn(secret, transcript)
        self.assertIn("ABCD-EFGH", result.stderr)

    def test_unexpected_failure_stops_before_any_mutation(self):
        (self.root / "fail").touch()
        result = self.run_proof()
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual([row[0] for row in self.calls()], ["curl", "curl"])
        self.assertIn("unexpected network failure", self.out.read_text())
        self.assertIn("[exit 1]", self.out.read_text())

    def test_dry_run_calls_no_tools_and_plans_every_step(self):
        result = self.run_proof("--dry-run")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.calls(), [])
        transcript = self.out.read_text()
        for heading in (
            "health",
            "oidc",
            "install",
            "device",
            "yank",
            "takedown",
            "kill-switch",
            "slash-tag",
        ):
            self.assertIn(f"## {heading}\n", transcript)
        self.assertIn("operator-assemble", transcript)
        self.assertIn("release/0.2.0", transcript)

    def test_only_and_local_clone(self):
        result = self.run_proof("--only", "install", sample=self.root)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(
            [row[0] for row in self.calls()], ["git", "ks", "ks", "ks", "ks"]
        )

    def test_kill_switch_restored_after_unexpected_refusal(self):
        (self.root / "wrong-pause").touch()
        result = self.run_proof("--only", "kill-switch")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(
            [row[1] for row in self.calls() if row[0] == "switch"], ["on", "off"]
        )
        self.assertFalse(json.loads((self.root / "state").read_text())["paused"])
        self.assertIn(
            "publish did not return HTTP 503 with publish_disabled",
            self.out.read_text(),
        )

    def test_oidc_still_checks_signed_index_without_gh(self):
        self.env["KS_GH"] = str(self.root / "missing-gh")
        result = self.run_proof("--only", "oidc")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.calls(), [["ks", "--json", "info", PACKAGE]])
        self.assertIn("Workflow watch skipped", self.out.read_text())

    def test_production_rejected_even_in_dry_run(self):
        for flags in ([], ["--dry-run"]):
            result = self.run_proof(*flags, environment="production")
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(self.calls(), [])
            self.assertFalse(self.out.exists())


if __name__ == "__main__":
    unittest.main()
