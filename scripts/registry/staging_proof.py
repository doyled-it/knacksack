"""Run the staging proof and record a sanitized Markdown transcript."""

import argparse
import datetime
import json
import os
import re
import secrets
import shlex
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

if sys.version_info < (3, 11):  # noqa: UP036
    sys.exit("The staging proof requires Python 3.11 or newer.")

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent
SCRATCH = REPO / "docs/superpowers/registry-live"
SAMPLE = "knacksack-registry-sample"
FIRST, DEVICE, TAKEDOWN = "0.1.0", "0.1.1", "0.1.2"
SLASH_TAG = "release/0.2.0"
# Accept the search fix or the PR 144 head. Add the new commit after a squash or rebase merge.
DELIST_SEARCH_FIX_COMMITS = (
    "5741460fc16835bfd9b71b48fc7795fe191d6b82",
    "4cff36fc1815c83659d237cf4ee4977e7a5d117f",
)
PACKAGE = re.compile(rf"[a-z0-9](?:[a-z0-9-]{{0,38}})/{SAMPLE}")
GITHUB_ORIGIN = re.compile(
    r"(?:https://github\.com/|git@github\.com:|ssh://git@github\.com/)"
    r"([^/]+/[^/]+?)(?:\.git)?/?",
    re.IGNORECASE,
)
DEVICE_PROMPT = re.compile(
    r"^Enter code (\S+) at (https://\S+) to authorize this registry command\.$"
)
TOKEN = re.compile(
    r"\b(?:gh[pousr]_[A-Za-z0-9_]+|github_pat_[A-Za-z0-9_]+|"
    r"eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+|"
    r"(?:Authorization:[ \t]*(?:Bearer|token)|Bearer)[ \t]+[^\s\"',]+|"
    r"token[ \t]+[^\s\"',]{20,}|"
    r"X-GitHub-Token:[ \t]*[^\s\"',]+)",
    re.IGNORECASE,
)


class ProofError(Exception):
    pass


def outside_git(path):
    path = path.resolve()
    return not any((parent / ".git").exists() for parent in (path, *path.parents))


def require(condition, message):
    if not condition:
        raise ProofError(message)


class Proof:
    def __init__(self, host, args, output, scratch):
        self.url = f"https://{host}"
        self.output = output
        self.scratch = scratch
        self.dry = args.dry_run
        self.roots = os.environ.get("KS_REGISTRY_ROOT_KEYS", "")
        self.oauth = os.environ.get("KS_STAGING_OAUTH_CLIENT_ID", "")
        self.staging_ref = os.environ.get("KS_STAGING_REF", "")
        self.lock_dir = args.outfile.resolve().parent / ".staging-proof-locks"
        keys = os.environ.get("KS_OPERATOR_KEY_DIR")
        self.keys = Path(keys).expanduser().resolve() if keys else None
        self.tools = {
            "curl": self.tool("KS_CURL", "curl"),
            "git": self.tool("KS_GIT", "git"),
            "gh": self.tool("KS_GH", "gh"),
            "ks": self.tool("KS_KS", "<KS_KS>"),
            "registry-tools": self.tool("KS_REGISTRY_TOOLS", "registry-tools"),
            "switch": self.tool("KS_KILL_SWITCH", str(HERE / "kill-switch.sh")),
        }
        self.redactions = {
            str(scratch): "<scratch>",
            str(REPO): "<repo>",
            self.url: "<registry>",
        }
        home = os.environ.get("HOME")
        if home and home != "/":
            self.redactions[home.rstrip("/")] = "<home>"
        if self.keys:
            self.redactions[str(self.keys)] = "<operator-media>"
        for name in (
            "GH_TOKEN",
            "GITHUB_TOKEN",
            "CLOUDFLARE_API_TOKEN",
            "CLOUDFLARE_ACCOUNT_ID",
            "ACTIONS_ID_TOKEN_REQUEST_TOKEN",
        ):
            value = os.environ.get(name)
            if value:
                self.redactions[value] = "[redacted]"
        self.codes = set()
        self.clone = scratch / "sample"
        self.cloned = False
        self.package = args.sample

    def tool(self, variable, default):
        name = os.environ.get(variable, default)
        found = shutil.which(name)
        return str(Path(found).absolute()) if found else name

    def clean(self, line):
        line = re.sub(r"\x1b\[[0-?]*[ -/]*[@-~]", "", line)
        line = re.sub(r"[\x00-\x08\x0b-\x1f\x7f]", "", line)
        line = re.sub(r"https://[^/\s@]+@", "https://[redacted]@", line)
        for value, replacement in sorted(
            self.redactions.items(), key=lambda item: -len(item[0])
        ):
            line = line.replace(value, replacement)
        for code in self.codes:
            line = line.replace(code, "[redacted]")
        return TOKEN.sub("[redacted]", line)

    def write(self, line=""):
        print(self.clean(line), file=self.output, flush=True)

    def run(
        self,
        tool,
        *args,
        cwd=None,
        expected=(0,),
        diagnostic=None,
        device=False,
        confirmation=False,
    ):
        command = [self.tools[tool], *map(str, args)]
        return self.command(
            command,
            cwd=cwd,
            expected=expected,
            diagnostic=diagnostic,
            device=device,
            confirmation=confirmation,
        )

    def command(
        self,
        command,
        *,
        cwd=None,
        expected=(0,),
        diagnostic=None,
        device=False,
        confirmation=False,
    ):
        self.write()
        shell = shlex.join(command)
        if cwd is not None:
            shell = f"cd {shlex.quote(str(cwd))} && {shell}"
        self.write("    $ " + shell.replace("\n", "\\n"))
        if self.dry:
            self.write("    [dry run]")
            return "", 0
        lines = []
        try:
            process = subprocess.Popen(
                command,
                cwd=cwd,
                stdin=None if confirmation else subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT,
                text=True,
                errors="replace",
            )
        except OSError as error:
            self.write(f"    {error.strerror}")
            self.write("    [command could not start]")
            raise ProofError(f"could not start {Path(command[0]).name}") from error
        with process:
            for raw in process.stdout:
                line = raw.rstrip("\r\n")
                prompt = DEVICE_PROMPT.fullmatch(line) if device else None
                if prompt:
                    self.codes.add(prompt[1])
                    print(line, file=sys.stderr, flush=True)
                self.write(f"    {line}")
                lines.append(raw)
            status = process.wait()
        self.write(f"    [exit {status}]")
        output = "".join(lines)
        require(status in expected, f"{Path(command[0]).name} exited {status}")
        if diagnostic and status:
            require(
                re.search(diagnostic, output, re.IGNORECASE),
                "expected refusal diagnostic was missing",
            )
        return output, status

    def confirm(self, message, phrase):
        self.write(f"{message} Type {phrase} to continue.")
        if not self.dry:
            print(f"{message} Type {phrase} to continue.", file=sys.stderr, flush=True)
            with open(sys.stdin.fileno(), "rb", buffering=0, closefd=False) as terminal:
                answer = terminal.readline().decode(errors="replace").strip()
            require(answer == phrase, "Confirmation failed.")

    def preflight(self, only):
        if not self.dry:
            require(
                shutil.which(self.tools["ks"]), "set KS_KS to the built staging client"
            )
            require(
                self.roots.strip(),
                "set KS_REGISTRY_ROOT_KEYS to the staging public roots",
            )
            if only in (None, "device", "yank", "slash-tag"):
                self.check_oauth()
            if only is None:
                self.check_operator_files()
        self.write("## Preflight")
        self.run("git", "rev-parse", "HEAD", cwd=REPO)
        self.ks(self.scratch, "--version")
        if only in (None, "takedown"):
            revision = self.staging_ref or "<staging-deployment-commit>"
            require(
                self.dry or re.fullmatch(r"[0-9a-f]{40}", revision),
                "set KS_STAGING_REF to the full deployed staging commit",
            )
            self.write(f"Staging deployment commit: {revision}")
            for commit in DELIST_SEARCH_FIX_COMMITS:
                _, status = self.run(
                    "git",
                    "merge-base",
                    "--is-ancestor",
                    commit,
                    revision,
                    cwd=REPO,
                    expected=(0, 1, 128),
                )
                if status == 0:
                    break
            else:
                raise ProofError(
                    "deploy PR 144 to staging first and fetch the deployed commit"
                )
        self.ready_health()
        if only is None:
            self.verify_operator_keys()

    def check_oauth(self):
        require(
            self.dry or self.oauth.strip(),
            "set KS_STAGING_OAUTH_CLIENT_ID to the staging OAuth client ID",
        )

    def select_sample(self):
        directory = Path(self.package)
        if directory.is_dir():
            self.write("## Sample source")
            if self.dry:
                self.redactions[str(directory.resolve())] = "<sample-source>"
            origin, _ = self.run(
                "git", "config", "--get", "remote.origin.url", cwd=directory.resolve()
            )
            match = GITHUB_ORIGIN.fullmatch(origin.strip())
            require(self.dry or match, "the sample checkout must have a GitHub origin")
            self.package = f"example/{SAMPLE}" if self.dry else match[1].lower()
        require(
            PACKAGE.fullmatch(self.package),
            f"expected owner/{SAMPLE} or its local checkout",
        )

    def prepare_clone(self):
        if not self.cloned:
            self.run(
                "git",
                "-c",
                "credential.helper=",
                "clone",
                "--no-checkout",
                "--",
                f"https://github.com/{self.package}.git",
                self.clone,
            )
            self.cloned = True

    def health_response(self):
        output, _ = self.fetch(
            "v1/health", "--write-out", "\nHTTP %{http_code}\n", fail=False
        )
        if self.dry:
            return {}, None
        body, _, status = output.rpartition("\nHTTP ")
        health = json.loads(body)
        require(
            health["deployment_id"] == "staging",
            "health deployment_id does not match staging",
        )
        require(health["frozen"] is False, "the staging writer is frozen")
        require(
            health["paused"] is True or health["paused"] is False,
            "health omitted the pause state",
        )
        return health, int(status.strip())

    def fetch(self, path, *options, fail=True):
        flags = ("--fail-with-body",) if fail else ()
        return self.run(
            "curl",
            "-q",
            "--silent",
            "--show-error",
            "--proto",
            "=https",
            "--connect-timeout",
            10,
            "--max-time",
            30,
            "--max-filesize",
            16 * 1024 * 1024,
            *flags,
            *options,
            f"{self.url}/{path}",
        )

    def ready_health(self):
        health, status = self.health_response()
        require(
            self.dry or (status == 200 and not health["paused"]),
            "staging health is not ready",
        )

    def health(self):
        self.fetch("status")
        self.fetch("")

        require(
            self.dry or self.roots.strip(),
            "set KS_REGISTRY_ROOT_KEYS to the staging public roots",
        )
        for name in ("keys.json", "meta.json", "snapshot.json"):
            data, _ = self.fetch(f"v1/{name}")
            if not self.dry:
                (self.scratch / name).write_text(data, encoding="utf-8")
        roots = []
        for pin in self.roots.split() or ["<staging-root-pins>"]:
            roots.extend(("--root", pin))
        self.run(
            "registry-tools",
            "verify-keys",
            *roots,
            "--file",
            self.scratch / "keys.json",
        )
        self.run(
            "registry-tools",
            "verify-meta",
            "--root-keys",
            ",".join(self.roots.split()) or "<staging-root-pins>",
            "--keys",
            self.scratch / "keys.json",
            "--meta",
            self.scratch / "meta.json",
            "--snapshot",
            self.scratch / "snapshot.json",
        )

    def ks(
        self,
        project,
        *args,
        expected=(0,),
        diagnostic=None,
        device=False,
        profile="read",
    ):
        require(
            self.dry or self.roots.strip(),
            "set KS_REGISTRY_ROOT_KEYS to the staging public roots",
        )
        if device:
            require(
                self.dry or self.oauth.strip(),
                "set KS_STAGING_OAUTH_CLIENT_ID to the staging OAuth client ID",
            )
        home = self.scratch / "homes" / profile
        if not self.dry:
            home.mkdir(parents=True, exist_ok=True)
        command = [
            "env",
            "-i",
            f"HOME={home}",
            "PATH=/usr/bin:/bin",
            "NO_COLOR=1",
            "TERM=dumb",
            "GIT_CONFIG_NOSYSTEM=1",
            "GIT_TERMINAL_PROMPT=0",
            f"KNACKSACK_REGISTRY_URL={self.url}",
            f"KNACKSACK_REGISTRY_ROOT_KEYS={self.roots or '<staging-root-pins>'}",
        ]
        if device:
            command.append(
                f"KNACKSACK_REGISTRY_OAUTH_CLIENT_ID={self.oauth or '<staging-client-id>'}"
            )
        command += [
            "sh",
            "-c",
            'printf "HOME=%s\\n" "$HOME"; exec "$@"',
            "sh",
            self.tools["ks"],
            *args,
        ]
        return self.command(
            command,
            cwd=project,
            expected=expected,
            diagnostic=diagnostic,
            device=device,
        )

    def json_ks(self, project, *args, **kwargs):
        data, status = self.ks(project, "--json", *args, **kwargs)
        if self.dry or status:
            return None
        # ks emits JSON on one line, after the isolated shell's HOME line and
        # any device authorization prompt on stderr.
        return json.loads(data.splitlines()[-1])

    def package_info(self):
        info = self.json_ks(self.scratch, "info", self.package)
        if self.dry:
            return {"delisted": False, "versions": []}
        packages = info["packages"]
        require(
            len(packages) == 1 and packages[0]["package"] == self.package,
            "signed index did not return exactly the requested package",
        )
        return packages[0]

    def info(self, version, yank=None, delisted=False):
        info = self.package_info()
        if not self.dry:
            require(
                info["delisted"] is delisted,
                "signed index reported the wrong delist state",
            )
            require(
                any(
                    row["version"] == version and row["yank"] == yank
                    for row in info["versions"]
                ),
                f"signed index did not report version {version} with yank state {yank}",
            )

    def search(self, present):
        packages = self.json_ks(self.scratch, "search", self.package)
        if not self.dry:
            found = any(row["package"] == self.package for row in packages)
            require(
                found == present,
                "verified search did not report the expected package visibility",
            )

    def project(self, name, lock_from=None):
        path = self.scratch / name
        if not self.dry:
            path.mkdir()
            if lock_from is not None:
                for file in ("ks.toml", "ks.lock"):
                    shutil.copyfile(lock_from / file, path / file)
            else:
                (path / "ks.toml").write_text("[dependencies]\n", encoding="utf-8")
        return path

    def add(self, project, version, **kwargs):
        self.ks(
            project, "add", "--registry", self.package, f"{SAMPLE}@={version}", **kwargs
        )

    def oidc(self):
        if self.dry or shutil.which(self.tools["gh"]):
            self.prepare_clone()
            commit, _ = self.run(
                "git",
                "rev-parse",
                "--verify",
                f"refs/tags/v{FIRST}^{{commit}}",
                cwd=self.clone,
            )
            ref = commit.strip() if not self.dry else "<initial-tag-commit>"
            require(
                self.dry or re.fullmatch(r"[a-f0-9]{40}", ref),
                "initial tag did not resolve to a commit",
            )
            run_id, _ = self.run(
                "gh",
                "run",
                "list",
                "--repo",
                self.package,
                "--workflow",
                "publish.yml",
                "--event",
                "push",
                "--commit",
                ref,
                "--limit",
                1,
                "--json",
                "databaseId",
                "--jq",
                ".[0].databaseId // empty",
            )
            run_id = run_id.strip() if not self.dry else "<workflow-run-id>"
            require(
                self.dry or run_id.isdecimal(),
                "workflow run is not visible yet; rerun --only oidc",
            )
            self.run(
                "gh",
                "run",
                "watch",
                run_id,
                "--repo",
                self.package,
                "--exit-status",
                "--compact",
            )
        else:
            self.write("Workflow watch skipped because gh is unavailable.")
        self.info(FIRST)

    def install(self):
        self.search(present=True)
        path = self.project("install")
        self.add(path, FIRST)
        self.ks(path, "lock", "--locked")
        self.ks(path, "list")

    def publish(self, tag, **kwargs):
        self.confirm(f"Push {tag} to the sample origin now.", tag)
        self.prepare_clone()
        ref = f"refs/tags/{tag}"
        self.run(
            "git",
            "-c",
            "credential.helper=",
            "fetch",
            "origin",
            f"{ref}:{ref}",
            cwd=self.clone,
        )
        self.run("git", "checkout", "--detach", f"refs/tags/{tag}", cwd=self.clone)
        return self.ks(
            self.clone, "--json", "publish", "--tag", tag, device=True, **kwargs
        )

    def publish_version(self, version):
        output, _ = self.publish(f"v{version}")
        if not self.dry:
            row = json.loads(output.splitlines()[-1])
            require(
                row["action"] == "published"
                and row["key"] == self.package
                and row["version"] == version,
                f"the registry did not publish {self.package} {version}",
            )
        self.info(version)

    def device(self):
        self.publish_version(DEVICE)

    def yank(self):
        info = self.package_info()
        version = next(
            (row for row in info["versions"] if row["version"] == DEVICE), None
        )
        require(
            self.dry
            or (
                not info["delisted"]
                and version is not None
                and version["yank"] in (None, "yank")
            ),
            f"the signed index does not have a usable sample version {DEVICE}",
        )
        if version is not None and version["yank"] == "yank":
            self.write(f"{DEVICE} is already yanked. Resuming at unyank.")
        else:
            self.check_ordinary_yank()
        self.ks(self.scratch, "unyank", self.package, DEVICE, device=True)
        self.info(DEVICE)

    def check_ordinary_yank(self):
        path = self.project("before-yank")
        self.add(path, DEVICE)
        self.ks(
            self.scratch,
            "yank",
            self.package,
            DEVICE,
            "--reason",
            "Staging proof",
            device=True,
        )
        self.info(DEVICE, yank="yank")
        self.add(
            self.project("ordinary-yank-refusal"),
            DEVICE,
            expected=(1,),
            diagnostic=self.no_version(DEVICE),
        )
        output, _ = self.ks(
            self.project("locked-yank", path), "sync", "--locked", profile="locked-yank"
        )
        require(
            self.dry or f"locked version {DEVICE} of {SAMPLE} is yanked" in output,
            "ordinary locked yank was not reported",
        )

    def operator_keys(self):
        directory = self.keys or Path("<operator-media>")
        for custodian in ("primary", "custodian"):
            key = f"staging-operator-{custodian}"
            yield key, directory / f"{key}.seed", directory / f"{key}.pub"

    def check_operator_files(self):
        require(
            self.keys and outside_git(self.keys),
            "set KS_OPERATOR_KEY_DIR to the operator media outside Git",
        )
        for key, seed, public in self.operator_keys():
            custodian = key.rsplit("-", 1)[-1]
            for suffix, path in (("seed", seed), ("pub", public)):
                require(
                    path.is_file() and outside_git(path),
                    f"missing {custodian} {suffix} file on external operator media",
                )

    def verify_operator_keys(self):
        for _, seed, public in self.operator_keys():
            self.run(
                "registry-tools", "check-key-pair", "--seed", seed, "--public", public
            )

    def operator(self, action, body):
        body_file = self.scratch / f"{action}.body.json"
        request = self.scratch / f"{action}.request.json"
        if not self.dry:
            body_file.write_text(json.dumps(body), encoding="utf-8")
        issued = (
            datetime.datetime.now(datetime.UTC).strftime("%Y-%m-%dT%H:%M:%SZ")
            if not self.dry
            else "<UTC>"
        )
        nonce = secrets.token_hex(16) if not self.dry else "<nonce>"
        fields = (
            "--deployment-id",
            "staging",
            "--action",
            action,
            "--body",
            body_file,
            "--issued-at",
            issued,
            "--nonce",
            nonce,
        )
        signers = []
        for key, seed, public in self.operator_keys():
            sig = self.scratch / f"{action}.{key}.sig.json"
            self.run(
                "registry-tools",
                "operator-sign",
                *fields,
                "--key-id",
                key,
                "--seed",
                seed,
                "--out",
                sig,
            )
            signers.extend(("--sig", sig, "--operator-key", f"{key}:{public}"))
        self.run(
            "registry-tools", "operator-assemble", *fields, *signers, "--out", request
        )
        self.fetch(
            f"v1/operator/{action}",
            "--header",
            "Content-Type: application/json",
            "--data-binary",
            f"@{request}",
        )

    @staticmethod
    def no_version(version):
        # The solver folds lines according to terminal width.
        return rf"has\s+no\s+versions\s+matching\s+`={re.escape(version)}`"

    def saved_lock(self):
        return self.lock_dir / self.package.replace("/", "-")

    def save_lock(self):
        locked = self.project("before-malware")
        self.add(locked, TAKEDOWN)
        if not self.dry:
            saved = self.saved_lock()
            saved.mkdir(parents=True, exist_ok=True)
            for name in ("ks.toml", "ks.lock"):
                shutil.copyfile(locked / name, saved / name)

    def require_saved_lock(self):
        saved = self.saved_lock()
        require(
            self.dry
            or all((saved / name).is_file() for name in ("ks.toml", "ks.lock")),
            "pre-takedown lock is missing; use a transcript path in the original proof directory",
        )
        return saved

    def takedown(self):
        info = self.package_info()
        version = next(
            (row for row in info["versions"] if row["version"] == TAKEDOWN), None
        )
        if info["delisted"]:
            require(
                version is not None and version["yank"] == "malware",
                "sample is delisted without the expected malware yank",
            )
            self.write("Takedown already recorded in the signed index.")
            return
        if not self.dry:
            self.check_operator_files()
            self.check_oauth()
            self.verify_operator_keys()
        self.confirm(
            f"Malware-yank {self.package} {TAKEDOWN} and delist the sample permanently.",
            "takedown staging",
        )
        if version is None:
            self.publish_version(TAKEDOWN)
        elif version["yank"] not in (None, "malware"):
            raise ProofError("the takedown version is ordinarily yanked")
        body = {"key": self.package, "reason": "Staging proof with an inert sample"}
        if version is None or version["yank"] != "malware":
            self.save_lock()
            self.operator("malware-yank", {**body, "version": TAKEDOWN})
        self.require_saved_lock()
        self.operator("delist", body)

    def takedown_check(self):
        self.info(TAKEDOWN, yank="malware", delisted=True)
        self.add(
            self.project("malware-refusal"),
            TAKEDOWN,
            profile="malware-refusal",
            expected=(1,),
            diagnostic=self.no_version(TAKEDOWN),
        )
        saved = self.require_saved_lock()
        self.ks(
            self.project("locked-malware", saved),
            "sync",
            "--locked",
            profile="locked-malware",
            expected=(1,),
            diagnostic=rf"locked version {re.escape(TAKEDOWN)} of\s+{SAMPLE}\s+is flagged as malware",
        )
        self.search(present=False)
        self.ks(
            self.project("short-name-refusal"),
            "add",
            SAMPLE,
            expected=(1,),
            diagnostic="no registry candidate matched",
        )

    def wait_for_pause(self, paused):
        deadline = time.monotonic() + 35
        while True:
            health, status = self.health_response()
            if self.dry or (
                health["paused"] is paused and status == (503 if paused else 200)
            ):
                return
            require(
                status in (200, 503) and time.monotonic() < deadline,
                "health did not report the expected pause and HTTP status",
            )
            time.sleep(2)

    def kill_switch(self):
        self.wait_for_pause(False)
        if not self.dry:
            print(
                "Type staging when kill-switch.sh asks to turn the switch on.",
                file=sys.stderr,
                flush=True,
            )
        self.run("switch", "on", "staging", confirmation=True)
        try:
            self.wait_for_pause(True)
            output, _ = self.fetch(
                "v1/publish",
                "--header",
                "Content-Type: application/json",
                "--data-binary",
                "{}",
                "--write-out",
                "\nHTTP %{http_code}\n",
                fail=False,
            )
            if not self.dry:
                body, _, status = output.rpartition("\nHTTP ")
                require(
                    status.strip() == "503"
                    and json.loads(body)["error"]["kind"] == "publish_disabled",
                    "publish did not return HTTP 503 with publish_disabled",
                )
        finally:
            if not self.dry:
                print(
                    "Type staging when kill-switch.sh asks to turn the switch off.",
                    file=sys.stderr,
                    flush=True,
                )
            self.run("switch", "off", "staging", confirmation=True)
            self.wait_for_pause(False)

    def slash_tag(self):
        _, status = self.publish(
            SLASH_TAG,
            expected=(0, 1),
            diagnostic=r"publish tag does not match the package version|the Git tag does not match the package",
        )
        if not status:
            self.info("0.2.0")


STEPS = {
    "health": Proof.health,
    "oidc": Proof.oidc,
    "install": Proof.install,
    "device": Proof.device,
    "yank": Proof.yank,
    "takedown": Proof.takedown,
    "takedown-check": Proof.takedown_check,
    "kill-switch": Proof.kill_switch,
    "slash-tag": Proof.slash_tag,
}


def main(host):
    parser = argparse.ArgumentParser(prog="staging-proof.sh")
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument("--only", choices=STEPS)
    parser.add_argument("environment", choices=("staging",))
    parser.add_argument("sample", metavar="sample-repo-dir-or-package")
    parser.add_argument("outfile", type=Path)
    args = parser.parse_args(sys.argv[2:])
    SCRATCH.mkdir(parents=True, exist_ok=True)
    # Use a new transcript so a failed retry cannot erase earlier evidence.
    with (
        tempfile.TemporaryDirectory(dir=SCRATCH, prefix="staging-proof.") as scratch,
        args.outfile.open("x", encoding="utf-8") as output,
    ):
        proof = Proof(host, args, output, Path(scratch))
        proof.write("# Staging registry proof")
        proof.write()
        proof.write(
            "Dry run. Commands shown below were not executed."
            if proof.dry
            else "Live staging results. Device codes and local paths are redacted."
        )
        proof.write()
        try:
            proof.select_sample()
            proof.preflight(args.only)
            for name, step in STEPS.items():
                if (
                    args.only
                    and name != args.only
                    and (args.only, name) != ("takedown", "takedown-check")
                ):
                    continue
                proof.write(f"## {name}")
                step(proof)
                proof.write()
        except (
            ProofError,
            OSError,
            ValueError,
            KeyError,
            TypeError,
            IndexError,
            KeyboardInterrupt,
        ) as error:
            message = (
                str(error)
                if isinstance(error, ProofError)
                else f"{type(error).__name__} in staging proof"
            )
            proof.write(f"Stopped: {message}")
            print(proof.clean(message), file=sys.stderr)
            return 1
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1]))
    except OSError as error:
        sys.exit(
            f"Could not create proof transcript or scratch directory: {error.strerror}"
        )
