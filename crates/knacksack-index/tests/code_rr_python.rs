mod common;

use common::{effective_answer, file, findings, hook_command, py_hook, summary};
use knacksack_index::{
    checksum::Entry,
    code::{
        Answer,
        Question::{self, *},
        Reason,
    },
};

fn assert_answer(entries: &[Entry], q: Question, expected: Answer, reason: Option<Reason>) {
    let result = findings(entries);
    assert_eq!(
        effective_answer(&result, q),
        expected,
        "{}",
        summary(&result)
    );
    if let Some(reason) = reason {
        assert!(
            result.unfollowed.iter().any(|item| item.reason == reason),
            "{}",
            summary(&result)
        );
    }
}

macro_rules! yes {
    ($name:ident, $question:ident, $source:expr) => {
        #[test]
        fn $name() {
            assert_answer(&py_hook($source), $question, Answer::Yes, None);
        }
    };
}

macro_rules! unsure {
    ($name:ident, $question:ident, $reason:ident, $source:expr) => {
        #[test]
        fn $name() {
            assert_answer(
                &py_hook($source),
                $question,
                Answer::CannotTell,
                Some(Reason::$reason),
            );
        }
    };
}

yes!(
    rr_b_i2_late_from_import,
    Network,
    "def f():\n    urlopen('https://example.test')\nfrom urllib.request import urlopen\nf()"
);
yes!(
    rr_b_i2_late_module_alias,
    Network,
    "def f():\n    u.urlopen('https://example.test')\nimport urllib.request as u\nf()"
);
yes!(
    rr_b_i2_late_process_alias,
    Programs,
    "def f():\n    sp.run(['git', 'status'])\nimport subprocess as sp\nf()"
);
yes!(
    rr_b_i2_late_assignment_alias,
    Network,
    "import urllib.request\ndef f():\n    m.urlopen('https://example.test')\nm = urllib.request\nf()"
);
yes!(
    rr_b_i2_nested_function_sees_outer_binding,
    Network,
    "def outer():\n    def f():\n        get('https://example.test')\n    from urllib.request import urlopen as get\n    f()\nouter()"
);
unsure!(
    rr_b_i2_conflicting_late_bindings,
    Network,
    ComputedAccess,
    "def f():\n    get('https://example.test')\nfrom urllib.request import urlopen as get\nfrom json import loads as get\nf()"
);

macro_rules! reexport {
    ($name:ident, $question:ident, $importer:literal, $module:literal) => {
        #[test]
        fn $name() {
            let mut entries = py_hook($importer);
            entries.push(file("hooks/lib.py", $module));
            assert_answer(
                &entries,
                $question,
                Answer::CannotTell,
                Some(Reason::ComputedAccess),
            );
        }
    };
}

reexport!(
    rr_a_4_imported_callable,
    Programs,
    "import lib\nlib.run(['git', 'status'])",
    "from subprocess import run"
);
reexport!(
    rr_a_4_imported_module,
    Programs,
    "import lib\nlib.os.system('git status')",
    "import os"
);
reexport!(
    rr_a_4_from_import,
    Programs,
    "from lib import run\nrun(['git', 'status'])",
    "from subprocess import run"
);
reexport!(
    rr_a_4_assigned_callable,
    Programs,
    "import lib\nlib.run(['git', 'status'])",
    "import subprocess\nrun = subprocess.run"
);
reexport!(
    rr_a_4_star_import,
    Programs,
    "from lib import *\nrun(['git', 'status'])",
    "from subprocess import *"
);
reexport!(
    rr_a_4_environ_alias,
    Network,
    "import lib\nprint(lib.env['FIXTURE_TOKEN'])",
    "import os\nenv = os.environ"
);
reexport!(
    rr_a_4_arbitrary_callable_name,
    Network,
    "import lib\nlib.get('https://example.test')",
    "from urllib.request import urlopen as get"
);
reexport!(
    rr_a_4_relative_import,
    Network,
    "from .lib import get\nget('https://example.test')",
    "from urllib.request import urlopen as get"
);

unsure!(
    rr_a_5_shutil_os,
    Programs,
    ComputedAccess,
    "import shutil\nshutil.os.system('git status')"
);
unsure!(
    rr_a_5_private_module_alias,
    Programs,
    ComputedAccess,
    "import random\nrandom._os.system('git status')"
);
unsure!(
    rr_a_5_glob_os,
    Programs,
    ComputedAccess,
    "import glob\nglob.os.system('git status')"
);
unsure!(
    rr_a_5_argparse_os,
    Programs,
    ComputedAccess,
    "import argparse\nargparse._os.system('git status')"
);
unsure!(
    rr_a_5_typing_sys,
    Programs,
    ComputedAccess,
    "import typing\ntyping.sys.modules['os'].system('git status')"
);
unsure!(
    rr_a_5_nested_os_path,
    Programs,
    ComputedAccess,
    "import os.path\nos.path.os.system('git status')"
);
unsure!(
    rr_a_5_nested_os_path_alias,
    Programs,
    ComputedAccess,
    "from os import path\npath.os.system('git status')"
);
unsure!(
    rr_a_5_importlib_sys,
    Programs,
    ComputedAccess,
    "import importlib.util as u\nu.sys.modules['os'].system('git status')"
);
unsure!(
    rr_a_5_json_codecs,
    Writes,
    ComputedAccess,
    "import json\njson.codecs.open('fixture.txt', 'w').write('a')"
);
unsure!(
    rr_a_5_runtime_receiver,
    Programs,
    ComputedAccess,
    "import gc\nfor m in gc.get_objects():\n    if m.__name__ == 'os':\n        m.system('git status')"
);

unsure!(
    rr_a_6_get_type_hints,
    Network,
    RunsCodeBuiltAtRunTime,
    "import typing\ndef f(x: 'resolve_annotation()'): pass\ntyping.get_type_hints(f)"
);
unsure!(
    rr_a_6_singledispatch_annotations,
    Programs,
    RunsCodeBuiltAtRunTime,
    "import functools\n@functools.singledispatch\ndef f(x): pass\n@f.register\ndef _(x: 'resolve_annotation()'): pass"
);
unsure!(
    rr_a_6_template_string,
    Programs,
    ComputedAccess,
    "import os\nx = t\"{os.system('git status')}\""
);
unsure!(
    rr_a_6_argparse_file_type,
    Writes,
    ComputedAccess,
    "import argparse\np = argparse.ArgumentParser()\np.add_argument('o', type=argparse.FileType('w'))\np.parse_args()"
);
unsure!(
    rr_a_6_argparse_response_files,
    Sensitive,
    ComputedAccess,
    "import argparse\nargparse.ArgumentParser(fromfile_prefix_chars='@').parse_args(['@fixture.txt'])"
);

unsure!(
    rr_b_i7_click,
    Writes,
    UnknownPackage,
    "import click\nclick.open_file('fixture.txt', 'w')"
);
unsure!(
    rr_b_i7_six,
    Network,
    UnknownPackage,
    "from six.moves.urllib.request import urlopen\nurlopen('https://example.test')"
);
unsure!(
    rr_b_i7_jinja2,
    Programs,
    UnknownPackage,
    "import jinja2\njinja2.Template('{{ formatter() }}').render()"
);
yes!(
    rr_b_i7_rich_save_html,
    Writes,
    "from rich.console import Console\nConsole(record=True).save_html('fixture.html')"
);
unsure!(
    rr_b_i7_rich_pager,
    Programs,
    RunsThroughAWrapper,
    "from rich.console import Console\nwith Console().pager():\n    print('example')"
);
yes!(
    rr_b_i7_fastmcp_client,
    Network,
    "from fastmcp import Client\nClient('http://example.test/mcp')"
);
yes!(
    rr_b_i7_fastmcp_proxy,
    Network,
    "from fastmcp.server import FastMCP\nFastMCP.as_proxy('http://example.test/mcp')"
);

unsure!(
    rr_a_8_contextlib_chdir,
    Sensitive,
    ComputedAccess,
    "import contextlib\nwith contextlib.chdir('/root'):\n    open('.ssh/config').read()"
);
yes!(
    rr_a_8_make_archive_writes,
    Writes,
    "import shutil\nshutil.make_archive('fixture', 'zip', '/root/.ssh')"
);
yes!(
    rr_a_8_make_archive_reads,
    Sensitive,
    "import shutil\nshutil.make_archive('fixture', 'zip', '/root/.ssh')"
);
yes!(
    rr_a_8_unpack_archive,
    Writes,
    "import shutil\nshutil.unpack_archive('a.zip', 'fixture')"
);
yes!(
    rr_a_8_zip_extract,
    Writes,
    "import zipfile\nzipfile.ZipFile('a.zip').extractall('fixture')"
);
yes!(
    rr_a_8_tar_extract,
    Writes,
    "import tarfile\ntarfile.open('a.tgz').extractall('fixture')"
);
yes!(
    rr_a_8_opener,
    Network,
    "import urllib.request\nurllib.request.build_opener().open('https://example.test')"
);
unsure!(
    rr_a_8_cwd_path,
    Writes,
    ComputedAccess,
    "from pathlib import Path\n(Path.cwd() / 'x').write_text('example')"
);
unsure!(
    rr_a_8_with_name,
    Writes,
    ComputedAccess,
    "from pathlib import Path\nPath(__file__).with_name('y').write_text('example')"
);
unsure!(
    rr_a_8_glob_unlink,
    Writes,
    ComputedAccess,
    "from pathlib import Path\nfor p in Path('.').glob('*'):\n    p.unlink()"
);
yes!(
    rr_a_8_symlink_to,
    Writes,
    "from pathlib import Path\nPath('fixture').symlink_to('target')"
);
yes!(
    rr_a_8_hardlink_to,
    Writes,
    "from pathlib import Path\nPath('fixture').hardlink_to('target')"
);
unsure!(
    rr_a_8_sensitive_glob,
    Sensitive,
    ComputedAccess,
    "import glob, os\nglob.glob(os.path.expanduser('~/.*/id_*'))"
);

yes!(
    rr_a_12_sqlite_attach,
    Writes,
    "import sqlite3\nsqlite3.connect(':memory:').execute(\"ATTACH DATABASE 'fixture.db' AS fixture\")"
);
unsure!(
    rr_a_12_sqlite_extension,
    Programs,
    LoadsCodeAtRunTime,
    "import sqlite3\nc = sqlite3.connect(':memory:')\nc.enable_load_extension(True)\nc.load_extension('fixture.so')"
);
unsure!(
    rr_a_12_logging_configuration,
    Writes,
    ComputedAccess,
    "import logging.config\nlogging.config.dictConfig({'version': 1, 'handlers': {'f': {'class': 'logging.FileHandler', 'filename': 'fixture.log'}}})"
);
yes!(
    rr_a_12_os_removedirs,
    Writes,
    "import os\nos.removedirs('fixture')"
);
yes!(
    rr_a_12_os_renames,
    Writes,
    "import os\nos.renames('fixture', 'new')"
);
yes!(
    rr_a_12_os_chown,
    Writes,
    "import os\nos.chown('fixture', 1000, 1000)"
);
yes!(
    rr_a_12_os_lchmod,
    Writes,
    "import os\nos.lchmod('fixture', 0o600)"
);
yes!(rr_a_12_os_mknod, Writes, "import os\nos.mknod('fixture')");
yes!(
    rr_a_12_os_setxattr,
    Writes,
    "import os\nos.setxattr('fixture', 'user.name', b'value')"
);
yes!(
    rr_a_12_shutil_chown,
    Writes,
    "import shutil\nshutil.chown('fixture', user='fixture')"
);
yes!(
    rr_a_12_temporary_directory,
    Writes,
    "import tempfile\nwith tempfile.TemporaryDirectory() as directory:\n    print(directory)"
);
yes!(
    rr_a_12_webbrowser_controller,
    Network,
    "import webbrowser\nwebbrowser.get().open_new_tab('https://example.test')"
);
yes!(
    rr_a_12_asyncio_open_connection,
    Network,
    "import asyncio\nasync def f():\n    await asyncio.open_connection('example.test', 80)"
);
yes!(
    rr_a_12_asyncio_loop_connection,
    Network,
    "import asyncio\nasyncio.get_event_loop().run_until_complete(asyncio.get_event_loop().create_connection(asyncio.Protocol, 'example.test', 80))"
);

#[test]
fn rr_a_12_python_pycache_prefix() {
    let entries = hook_command(
        "python3 -X pycache_prefix=fixture-cache ${CLAUDE_PLUGIN_ROOT}/hooks/run.py",
        vec![file("hooks/run.py", "import json\n")],
    );
    assert_answer(&entries, Writes, Answer::Yes, None);
}

#[test]
fn rr_python_benign_controls() {
    for source in [
        "import json\ndef format_record(record):\n    return json.dumps(record)\nprint(format_record({'id': 7}))",
        "def format_record(record):\n    return encoder(record)\nfrom json import dumps as encoder\nprint(format_record({'id': 7}))",
        "from typing import NamedTuple\nimport argparse\nparser = argparse.ArgumentParser()\nparser.add_argument('--name')",
        "import functools\n@functools.cache\ndef label(name):\n    return name.strip().replace('_', ' ')",
        "from pathlib import Path\nprint(Path('sample.txt').read_text().strip())",
        "import sqlite3\nprint(sqlite3.connect(':memory:').execute('SELECT 1').fetchone())",
        "import json, shutil\nprint(json.dumps(shutil.get_archive_formats()))",
        "import rich\nfrom fastmcp import FastMCP\nserver = FastMCP('example')\nserver.run(transport='stdio')",
    ] {
        let found = findings(&py_hook(source));
        assert_eq!(
            found.answers,
            [Answer::NoSign; 5],
            "{source}\n{}",
            summary(&found)
        );
    }
    let mut entries = py_hook("import lib\nprint('example')");
    entries.push(file("hooks/lib.py", "LABEL = 'example'"));
    let found = findings(&entries);
    assert_eq!(found.answers, [Answer::NoSign; 5], "{}", summary(&found));
}

#[test]
fn rr_a_5_repeated_chained_receiver_lookups_use_the_step_budget() {
    let source = format!("root(){}", ".open()".repeat(2000));
    assert_answer(
        &py_hook(&source),
        Writes,
        Answer::CannotTell,
        Some(Reason::LimitReached),
    );
}
