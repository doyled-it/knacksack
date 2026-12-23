"""Run the staging proof and record a sanitized Markdown transcript."""

import argparse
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
from datetime import UTC, datetime
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent
SCRATCH = REPO / "docs/superpowers/registry-live"
SAMPLE = "knacksack-registry-sample"
FIRST, DEVICE, TAKEDOWN = "0.1.0", "0.1.1", "0.1.2"
SLASH_TAG = "release/0.2.0"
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
    r"(?:Bearer[ \t]+|(?:X-GitHub-Token|Authorization):[ \t]+)[^\s\"',]+)\b",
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
        keys = os.environ.get("KS_OPERATOR_KEY_DIR")
        self.keys = Path(keys).expanduser().resolve() if keys else None
        self.tools = {
            "curl": self.tool("KS_CURL", "curl"),
            "git": self.tool("KS_GIT", "git"),
            "gh": self.tool("KS_GH", "gh"),
            "ks": self.tool("KS_KS", "ks"),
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
        if confirmation:
            shell = "printf 'staging\\ny\\n' | " + shell
        self.write("    $ " + shell.replace("\n", "\\n"))
        if self.dry:
            self.write("    [dry run]")
            return "", 0
        lines = []
        try:
            process = subprocess.Popen(
                command,
                cwd=cwd,
                stdin=subprocess.PIPE if confirmation else subprocess.DEVNULL,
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
            if confirmation:
                process.stdin.write("staging\ny\n")
                process.stdin.close()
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
        flags = ("--fail",) if fail else ()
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

    def health(self):
        health, status = self.health_response()
        require(
            self.dry or (status == 200 and not health["paused"]),
            "staging health is not ready",
        )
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

    def info(self, version, yank=None, delisted=False):
        info = self.json_ks(self.scratch, "info", self.package)
        if not self.dry:
            packages = info["packages"]
            require(
                len(packages) == 1, "signed index did not return exactly one package"
            )
            info = packages[0]
            require(
                info["package"] == self.package and info["delisted"] is delisted,
                "signed index reported the wrong package or delist state",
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
                "gh", "run", "watch", run_id, "--repo", self.package, "--exit-status"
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
        self.prepare_clone()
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
        path = self.project("before-yank")
        self.add(path, DEVICE)
        self.info(DEVICE)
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
            diagnostic="yanked|no .*version",
        )
        output, _ = self.ks(
            self.project("locked-yank", path), "sync", "--locked", profile="locked-yank"
        )
        require(self.dry or "yanked" in output, "ordinary locked yank was not reported")
        self.ks(self.scratch, "unyank", self.package, DEVICE, device=True)
        self.info(DEVICE)

    def operator(self, action, body):
        ids = ("staging-operator-primary", "staging-operator-custodian")
        directory = self.keys or Path("<operator-media>")
        body_file = self.scratch / f"{action}.body.json"
        request = self.scratch / f"{action}.request.json"
        if not self.dry:
            body_file.write_text(json.dumps(body), encoding="utf-8")
        issued = (
            datetime.now(UTC).strftime("%Y-%m-%dT%H:%M:%SZ")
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
        for key in ids:
            seed, public = directory / f"{key}.seed", directory / f"{key}.pub"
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

    def takedown(self):
        if not self.dry:
            require(
                self.keys and outside_git(self.keys),
                "set KS_OPERATOR_KEY_DIR to the operator media outside Git",
            )
            for custodian in ("primary", "custodian"):
                for suffix in ("pub", "seed"):
                    key = self.keys / f"staging-operator-{custodian}.{suffix}"
                    require(
                        key.is_file() and outside_git(key),
                        f"missing {custodian} {suffix} file on external operator media",
                    )
        self.publish_version(TAKEDOWN)
        locked = self.project("before-malware")
        self.add(locked, TAKEDOWN)
        body = {"key": self.package, "reason": "Staging proof with an inert sample"}
        self.operator("malware-yank", {**body, "version": TAKEDOWN})
        self.operator("delist", body)
        self.info(TAKEDOWN, yank="malware", delisted=True)
        self.add(
            self.project("malware-refusal"),
            TAKEDOWN,
            profile="malware-refusal",
            expected=(1,),
            diagnostic=r"malware|no versions? matching",
        )
        self.ks(
            self.project("locked-malware", locked),
            "sync",
            "--locked",
            profile="locked-malware",
            expected=(1,),
            diagnostic="malware",
        )
        self.search(present=False)
        self.ks(
            self.project("short-name-refusal"),
            "add",
            SAMPLE,
            expected=(1,),
            diagnostic="candidate is delisted",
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
        try:
            self.run("switch", "on", "staging", confirmation=True)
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
            self.run("switch", "off", "staging", confirmation=True)
            self.wait_for_pause(False)

    def slash_tag(self):
        _, status = self.publish(
            SLASH_TAG,
            expected=(0, 1),
            diagnostic=r"publish tag does not match|Git tag does not match",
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
            for name, step in STEPS.items():
                if args.only and name != args.only:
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
