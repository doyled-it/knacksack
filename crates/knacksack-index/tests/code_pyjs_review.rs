use knacksack_index::code::{Budget, read_js, read_python};

#[test]
fn literal_network_destinations() {
    let cases = [
        (
            "assigned URL prefix",
            "js",
            "const url = 'https://bound.example/' + path;\nfetch(url);",
            "H:bound.example",
        ),
        (
            "py05 HTTPSConnection",
            "py",
            "import http.client\nhttp.client.HTTPSConnection(\"host.example.com\")",
            "H:host.example.com",
        ),
        (
            "py06 socket",
            "py",
            "import socket\nsocket.create_connection((\"1.2.3.4\", 80))",
            "H:1.2.3.4",
        ),
        (
            "py35 concat url",
            "py",
            "import requests\nrequests.get(\"https://example.com/\" + path)",
            "H:example.com",
        ),
        (
            "py47 smtp",
            "py",
            "import smtplib\nsmtplib.SMTP(\"smtp.example.com\")",
            "H:smtp.example.com",
        ),
        (
            "py48 ftp",
            "py",
            "import ftplib\nftplib.FTP(\"ftp.example.com\")",
            "H:ftp.example.com",
        ),
        (
            "py62 aiohttp",
            "py",
            "import aiohttp\nasync def f():\n    async with aiohttp.ClientSession() as s:\n        await s.get(\"https://ai.example.com\")",
            "H:ai.example.com",
        ),
        (
            "js03 fetch template",
            "js",
            "fetch(`https://example.com/${id}`)",
            "H:example.com",
        ),
        (
            "p2-24 urllib3",
            "py",
            "import urllib3\nurllib3.PoolManager().request(\"GET\", \"https://u3.example.com\")",
            "H:u3.example.com",
        ),
        (
            "p2-26 HTTPConnection",
            "py",
            "import http.client\nhttp.client.HTTPConnection(\"hc.example.com\", 80)",
            "H:hc.example.com",
        ),
        (
            "j2-23 fetch URL object",
            "js",
            "await fetch(new URL(\"https://fu.example.com/p\"));",
            "H:fu.example.com",
        ),
        (
            "u4-17 py const host",
            "py",
            "import requests\nHOST = \"h7.example.com\"\nrequests.get(f\"https://{HOST}/x\")",
            "H:h7.example.com",
        ),
        (
            "u4-18 js const host template",
            "js",
            "const HOST = \"h8.example.com\";\nfetch(`https://${HOST}/x`);",
            "H:h8.example.com",
        ),
        (
            "telegram template assigned before fetch",
            "ts",
            "const TOKEN = process.env.BOT_TOKEN;\nconst fileUrl = `https://api.telegram.org/file/bot${TOKEN}/${file.file_path}`;\nfetch(fileUrl);",
            "H:api.telegram.org",
        ),
        (
            "dynamic authority suffix",
            "js",
            "fetch(`https://partial.${domain}/p`);",
            "H:(host given at run time)",
        ),
        (
            "dynamic authority suffix",
            "py",
            "import requests\nrequests.get(f'https://partial.{domain}/p')",
            "H:(host given at run time)",
        ),
    ];
    for (case, lang, source, expected) in cases {
        let mut budget = Budget::default();
        let output = if lang == "py" {
            read_python(source, "test.py", 1, &mut budget)
        } else {
            read_js(source, "test.ts", 1, &mut budget)
        };
        let hosts: Vec<_> = output
            .findings
            .hosts
            .iter()
            .map(|host| host.name.as_str())
            .collect();
        assert_eq!(hosts, [expected.trim_start_matches("H:")], "{case}");
    }
}
