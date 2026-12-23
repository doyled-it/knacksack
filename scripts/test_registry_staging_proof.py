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
        if (root / 'redaction').exists():
            print((root / 'redaction').read_text())
            sys.exit(1)
        print(json.dumps({'deployment_id': 'production' if (root / 'production').exists() else 'staging', 'paused': state.get('paused', False),
                          'frozen': (root / 'frozen').exists(), 'status': 'ok'}))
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
    if 'merge-base' in args and (root / 'search-fix-ancestor').exists():
        ancestor = (root / 'search-fix-ancestor').read_text()
        sys.exit(0 if args[2] == ancestor else 1)
    if 'rev-parse' in args:
        print('a' * 40)
    if 'config' in args:
        print('https://github.com/' + package)
elif tool == 'gh' and args[:2] == ['run', 'list']:
    print('123')
elif tool == 'switch':
    with open(sys.stdin.fileno(), 'rb', buffering=0, closefd=False) as terminal:
        assert terminal.readline().strip() == b'staging'
    save(paused=args[0] == 'on')
elif tool == 'registry-tools':
    if '--out' in args:
        Path(args[args.index('--out') + 1]).write_text('{}')
elif tool == 'ks':
    assert 'ACTIONS_ID_TOKEN_REQUEST_TOKEN' not in os.environ
    assert 'GH_TOKEN' not in os.environ
    assert os.environ['HOME'] != str(root)
    assert os.environ['KNACKSACK_REGISTRY_URL'].startswith('https://')
    command = next((arg for arg in args if not arg.startswith('--')), '--version')
    if command == 'search':
        print(json.dumps([] if state.get('delist') else [{'package': package}]))
    elif command == 'publish':
        print('Enter code ABCD-EFGH at https://example.org/device to authorize this registry command.')
        print('Authorization: Bearer ghp_sampleSecretValue')
        print('home:', root)
        tag = args[-1]
        if tag == 'v0.1.2':
            save(third=True)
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
        ][:3 if state.get('third') else 2]}]}))
    elif command == 'add':
        spec = args[-1]
        if state.get('yanked') and spec.endswith('0.1.1'):
            if (root / 'wrong-refusal').exists():
                refuse('could not reach the registry')
            refuse('`knacksack-registry-sample` has no versions matching `=0.1.1`;')
        if state.get('malware-yank') and spec.endswith('0.1.2'):
            refuse('`knacksack-registry-sample` has no versions matching `=0.1.2`;')
        if state.get('delist') and spec == 'knacksack-registry-sample':
            refuse('no registry candidate matched')
        Path('ks.toml').write_text('[dependencies]\n')
        Path('ks.lock').write_text(spec)
    elif command == 'sync':
        if state.get('malware-yank') and '0.1.2' in Path('ks.lock').read_text():
            refuse('locked version 0.1.2 of knacksack-registry-sample is flagged as malware')
        print('locked version 0.1.1 of knacksack-registry-sample is yanked')
""".lstrip()


class StagingProof(unittest.TestCase):
    def setUp(self):
        SCRATCH.mkdir(parents=True, exist_ok=True)
        self.tmp = tempfile.TemporaryDirectory(dir=SCRATCH)
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.out = self.root / "proof.md"
        home = tempfile.TemporaryDirectory()
        self.addCleanup(home.cleanup)
        self.env = {
            **os.environ,
            "HOME": home.name,
            "GH_TOKEN": "opaque-environment-value",
            "CLOUDFLARE_ACCOUNT_ID": "isolated-account-id",
            "KS_STAGING_REF": "a" * 40,
        }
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

    def run_proof(self, *flags, environment="staging", sample=PACKAGE, answers=None):
        return subprocess.run(
            ["sh", str(RUNNER), *flags, environment, str(sample), str(self.out)],
            env=self.env,
            input=answers
            if answers is not None
            else (
                "v0.1.1\ntakedown staging\nv0.1.2\nstaging\nstaging\nrelease/0.2.0\n"
            ),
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
            if row[0] == "ks" and row[1:] != ["--version"]:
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
                "info",
                "add",
                "yank",
                "info",
                "add",
                "sync",
                "unyank",
                "info",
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
            [
                "gh",
                "run",
                "watch",
                "123",
                "--repo",
                PACKAGE,
                "--exit-status",
                "--compact",
            ],
            commands,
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
        self.assertEqual(
            [row[0] for row in self.calls()],
            ["git", "ks", "git", "curl", "registry-tools", "registry-tools", "curl"],
        )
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
            "takedown-check",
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
            [row[0] for row in self.calls()],
            ["git", "git", "ks", "curl", "ks", "ks", "ks", "ks"],
        )

    def test_kill_switch_restored_after_unexpected_refusal(self):
        (self.root / "wrong-pause").touch()
        result = self.run_proof("--only", "kill-switch", answers="staging\nstaging\n")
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
        self.assertEqual(self.calls()[-1:], [["ks", "--json", "info", PACKAGE]])
        self.assertIn("Workflow watch skipped", self.out.read_text())

    def assert_redaction(self, line, visible, hidden):
        (self.root / "redaction").write_text(line + "\n")
        result = self.run_proof("--only", "install")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(visible, self.out.read_text())
        self.assertNotIn(hidden, self.out.read_text())

    def test_redacts_home(self):
        self.assert_redaction(
            "path " + self.env["HOME"], "path <home>", self.env["HOME"]
        )

    def test_redacts_repo(self):
        self.assert_redaction(f"path {REPO}", "path <repo>", str(REPO))

    def test_redacts_environment_token(self):
        token = self.env["GH_TOKEN"]
        self.assert_redaction("environment " + token, "environment [redacted]", token)

    def test_redacts_github_token(self):
        token = "opaque-github-token-value"
        self.env["GITHUB_TOKEN"] = token
        self.assert_redaction(f"environment {token}", "environment [redacted]", token)

    def test_redacts_cloudflare_api_token(self):
        token = "opaque-cloudflare-api-value"
        self.env["CLOUDFLARE_API_TOKEN"] = token
        self.assert_redaction(f"environment {token}", "environment [redacted]", token)

    def test_redacts_oidc_request_token(self):
        token = "opaque-oidc-request-value"
        self.env["ACTIONS_ID_TOKEN_REQUEST_TOKEN"] = token
        self.assert_redaction(f"environment {token}", "environment [redacted]", token)

    def test_redacts_github_token_header(self):
        token = "header-secret-78af"
        self.assert_redaction(f"X-GitHub-Token: {token}", "[redacted]", token)

    def test_redacts_fine_grained_pat(self):
        token = "github_pat_fixtureSecret84"
        self.assert_redaction(f"credential {token}", "credential [redacted]", token)

    def test_redacts_jwt(self):
        token = "eyJfixture.claims_31.signature-17"
        self.assert_redaction(f"credential {token}", "credential [redacted]", token)

    def test_redacts_long_bare_token(self):
        token = "bareOpaqueTokenValue12345"
        self.assert_redaction(f"token {token}", "[redacted]", token)

    def test_preserves_device_token_expired_diagnostic(self):
        self.assert_redaction(
            "device token expired", "device token expired", "[redacted]"
        )

    def test_redacts_bearer(self):
        self.assert_redaction(
            "Authorization: Bearer abc123opaque", "[redacted]", "abc123opaque"
        )

    def test_redacts_token_scheme(self):
        self.assert_redaction(
            "Authorization: token opaque123", "[redacted]", "opaque123"
        )

    def test_redacts_url_userinfo(self):
        self.assert_redaction(
            "https://user:pass@example.org/path",
            "https://[redacted]@example.org/path",
            "user:pass",
        )

    def test_redacts_cloudflare_account(self):
        account = self.env["CLOUDFLARE_ACCOUNT_ID"]
        self.assert_redaction("account " + account, "account [redacted]", account)

    def test_operator_media_in_git_is_refused(self):
        self.env["KS_OPERATOR_KEY_DIR"] = str(self.root)
        result = self.run_proof()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("operator media outside Git", result.stderr)
        self.assertEqual(self.calls(), [])

    def test_preflight_refuses_missing_seeds_before_any_step(self):
        (
            Path(self.env["KS_OPERATOR_KEY_DIR"]) / "staging-operator-primary.seed"
        ).unlink()
        result = self.run_proof()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("missing primary seed file", result.stderr)
        self.assertEqual(self.calls(), [])

    def test_full_preflight_refuses_missing_pins_and_oauth(self):
        for name in ("KS_REGISTRY_ROOT_KEYS", "KS_STAGING_OAUTH_CLIENT_ID"):
            with self.subTest(name=name):
                value = self.env.pop(name)
                result = self.run_proof()
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(name, result.stderr)
                self.assertEqual(self.calls(), [])
                self.out.unlink()
                self.env[name] = value

    def test_refusal_requires_matching_client_diagnostic(self):
        (self.root / "wrong-refusal").touch()
        result = self.run_proof("--only", "yank")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("expected refusal diagnostic was missing", result.stderr)

    def test_only_checks_deployment_id_before_mutation(self):
        (self.root / "production").touch()
        result = self.run_proof("--only", "device")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("health deployment_id does not match staging", result.stderr)
        self.assertFalse(any("publish" in row for row in self.calls()))

    def test_frozen_writer_refused(self):
        (self.root / "frozen").touch()
        result = self.run_proof("--only", "device")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("staging writer is frozen", result.stderr)
        self.assertFalse(any("publish" in row for row in self.calls()))

    def test_host_override_refused(self):
        self.env["KS_REGISTRY_HOST"] = "registry.example.org"
        result = self.run_proof("--dry-run")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("must match the tracked staging host", result.stderr)
        self.assertEqual(self.calls(), [])

    def test_takedown_requires_deployed_search_fix(self):
        (self.root / "search-fix-ancestor").touch()
        result = self.run_proof("--only", "takedown")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("deploy PR 144 to staging first", result.stderr)
        self.assertFalse(any("publish" in row for row in self.calls()))

    def assert_takedown_accepts_search_fix(self, ancestor):
        (self.root / "search-fix-ancestor").write_text(ancestor)
        result = self.run_proof("--only", "takedown", answers="stop\n")
        self.assertIn("Confirmation failed", result.stderr)
        self.assertIn(
            [
                "git",
                "merge-base",
                "--is-ancestor",
                ancestor,
                self.env["KS_STAGING_REF"],
            ],
            self.calls(),
        )

    def test_takedown_accepts_original_search_fix(self):
        self.assert_takedown_accepts_search_fix(
            "5741460fc16835bfd9b71b48fc7795fe191d6b82"
        )

    def test_takedown_accepts_search_fix_pr_head(self):
        self.assert_takedown_accepts_search_fix(
            "4cff36fc1815c83659d237cf4ee4977e7a5d117f"
        )

    def test_missing_saved_lock_prevents_delist_after_malware_yank(self):
        (self.root / "state").write_text(
            json.dumps({"third": True, "malware-yank": True})
        )
        result = self.run_proof("--only", "takedown", answers="takedown staging\n")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("pre-takedown lock is missing", result.stderr)
        self.assertFalse(any("operator-sign" in row for row in self.calls()))
        self.assertFalse(any("/v1/operator/" in row[-1] for row in self.calls()))

        saved = self.root / ".staging-proof-locks" / PACKAGE.replace("/", "-")
        saved.mkdir(parents=True)
        (saved / "ks.toml").write_text("[dependencies]\n")
        (saved / "ks.lock").write_text(f"{SHORT}@=0.1.2")
        self.out = self.root / "resume-with-lock.md"
        (self.root / "calls").unlink()
        result = self.run_proof("--only", "takedown", answers="takedown staging\n")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(
            [
                row[-1].rsplit("/", 1)[-1]
                for row in self.calls()
                if "/v1/operator/" in row[-1]
            ],
            ["delist"],
        )

    def test_resumes_yank_from_signed_yanked_state(self):
        (self.root / "state").write_text(json.dumps({"yanked": True}))
        result = self.run_proof("--only", "yank")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("already yanked", self.out.read_text())
        self.assertEqual(
            [arg for row in self.calls() if row[0] == "ks" for arg in row[1:2]],
            ["--version", "--json", "unyank", "--json"],
        )
        self.assertFalse(json.loads((self.root / "state").read_text())["yanked"])

    def test_declining_takedown_prevents_writes(self):
        result = self.run_proof("--only", "takedown", answers="stop\n")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("Confirmation failed", result.stderr)
        self.assertFalse(
            any("publish" in row or "operator-sign" in row for row in self.calls())
        )

    def test_resumes_takedown_and_read_only_check(self):
        result = self.run_proof(
            "--only", "takedown", answers="takedown staging\nv0.1.2\n"
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        for step in ("takedown-check", "takedown"):
            with self.subTest(step=step):
                self.out = self.root / f"retry-{step}.md"
                (self.root / "calls").unlink()
                result = self.run_proof("--only", step, answers="")
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertFalse(
                    any(
                        "publish" in row or "operator-sign" in row
                        for row in self.calls()
                    )
                )
                self.assertIn("no registry candidate matched", self.out.read_text())

    def test_stub_refusals_match_client_source(self):
        # The client prints fresh-add refusals in resolve/explain.rs:949 and
        # locked refusals and warnings in resolve/lockgen.rs:595 and :622.
        # The local and service tag refusals are in registry_client/publish.rs:186 and :431.
        source = REPO / "crates/knacksack/src"
        for file, template, message in (
            (
                "resolve/explain.rs",
                "{name} has no versions matching `{text}`",
                "`knacksack-registry-sample` has no versions matching `=0.1.1`;",
            ),
            (
                "resolve/explain.rs",
                "{name} has no versions matching `{text}`",
                "`knacksack-registry-sample` has no versions matching `=0.1.2`;",
            ),
            (
                "resolve/lockgen.rs",
                "locked version {} of {} is flagged as malware",
                "locked version 0.1.2 of knacksack-registry-sample is flagged as malware",
            ),
            (
                "resolve/lockgen/roots.rs",
                "no registry candidate matched",
                "no registry candidate matched",
            ),
            (
                "registry_client/publish.rs",
                "publish tag does not match the package version",
                "publish tag does not match the package version",
            ),
        ):
            with self.subTest(message=message):
                self.assertIn(template, (source / file).read_text())
                self.assertIn(f"refuse({message!r})", STUB)

        runner = (RUNNER.parent / "staging_proof.py").read_text()
        warning = "locked version {version} of {} is yanked"
        self.assertIn(f'"{warning}"', (source / "resolve/lockgen.rs").read_text())
        self.assertIn(
            warning.replace("{version}", "{DEVICE}").replace("{}", "{SAMPLE}"), runner
        )
        service_tag = "the Git tag does not match the package"
        self.assertIn(
            f'"{service_tag}"', (source / "registry_client/publish.rs").read_text()
        )
        self.assertIn(f"|{service_tag}", runner)

    def test_production_rejected_even_in_dry_run(self):
        for flags in ([], ["--dry-run"]):
            result = self.run_proof(*flags, environment="production")
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(self.calls(), [])
            self.assertFalse(self.out.exists())


if __name__ == "__main__":
    unittest.main()
