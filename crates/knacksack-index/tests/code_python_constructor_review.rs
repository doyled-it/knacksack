use knacksack_index::code::{Budget, read_python};

#[test]
fn constructors_do_not_report_hosts_and_calls_keep_their_own_evidence() {
    let source = r#"import requests, boto3, socket
s = requests.Session()
s.get("https://s.example.com/a")
boto3.client("s3").upload_file("a", "b", "c")
client = boto3.resource("sqs")
client.put_object(Key="x")
boto3.client(service).get_object(Key="x")
socket.socket().connect(("sc.example.com", 80))
sock = socket.socket()
sock.connect(("assigned.example.com", 80))
"#;
    let got = read_python(source, "hook.py", 1, &mut Budget::default()).findings;
    let mut hosts: Vec<_> = got
        .hosts
        .iter()
        .map(|item| (item.line, item.name.as_str()))
        .collect();
    hosts.sort_unstable();
    assert_eq!(
        hosts,
        [
            (3, "s.example.com"),
            (4, "s3.amazonaws.com (AWS region endpoint)"),
            (6, "sqs.amazonaws.com (AWS region endpoint)"),
            (7, "(host given at run time)"),
            (8, "sc.example.com"),
            (10, "assigned.example.com"),
        ],
        "{got:?}"
    );
    assert!(got.unfollowed.is_empty(), "{got:?}");
}
