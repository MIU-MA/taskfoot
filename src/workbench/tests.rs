use super::*;

#[test]
fn replies_keep_json_types_and_escape_labels() {
    let read = |s: String| serde_json::from_str::<Value>(&s).unwrap();
    let ok = |data| read(reply::<Value>(42, Ok(data)));
    for v in [
        Value::Null,
        json!({"label":"<tag>\n\"中文\"","rows":[null, 47]}),
        json!(false),
    ] {
        assert_eq!(ok(v.clone()), json!({"id":42,"value":v}));
    }
    assert_eq!(
        read(reply::<Value>(19, Err("区间缺失".to_string()))),
        json!({"id":19,"error":"区间缺失"})
    );
    let data = monitor::Snapshot {
        rows: vec![monitor::Reading {
            name: "demo.exe".into(),
            group: "tools",
            pid: 12,
            parent: None,
            started: 8000,
            bytes: 16,
            cpu: None,
            delta: Some(-3),
        }],
        count: 1,
        sum: 16,
        skipped: 0,
        total: 2048,
        used: 1024,
        cpu: Some(1.25),
        cores: 4,
    };
    let expected = json!({"id":12,"value":data});
    assert_eq!(read(reply(12, Ok(data))), expected);
}
#[test]
fn switches_resolve_to_the_expected_page_only() {
    let parse = |args: &[&str]| startup(&args.iter().map(OsString::from).collect::<Vec<_>>());
    assert_eq!(parse(&[]).unwrap()["page"], "live");
    assert_eq!(parse(&[]), parse(&["--full"]));
    for args in [&[][..], &["--dark"], &["--light"]] {
        let state = parse(args).unwrap();
        assert_ne!(state["lite"], true);
        assert_ne!(state["legacyHome"], true);
    }
    assert_ne!(parse(&["--dark", "--full"]).unwrap()["lite"], true);
    assert_eq!(parse(&["--lite"]).is_some(), cfg!(windows));
    assert!(parse(&["--lite", "--full"]).is_none());
    assert_eq!(parse(&["--scan"]).unwrap()["page"], "disk");
    assert_eq!(parse(&["--dark", "--history"]).unwrap()["theme"], "dark");
    let timeline = parse(&["--light", "--timeline"]).unwrap();
    assert_eq!(timeline["page"], "history");
    assert_eq!(timeline["mode"], "activity");
    assert!(parse(&["--timeline", "extra"]).is_none());
    let id = uuid::Uuid::new_v4().to_string();
    for flag in ["--bill", "--trace"] {
        let state = parse(&["--light", flag, &id]).unwrap();
        assert_eq!(state["page"], "history");
        assert_eq!(state["bill"], flag == "--bill");
        assert_eq!(state["run"], id);
    }
    for invalid in [
        &["--dark", "--light"][..],
        &["--history", "extra"],
        &["--trace", "not-an-id"],
        &["--bill"],
        &["--light", "relative"],
        &["--other"],
    ] {
        assert!(parse(invalid).is_none());
    }
    #[cfg(windows)]
    {
        assert_eq!(
            parse(&["--light", r#"D:\中文 空格"#]).unwrap()["page"],
            "disk"
        );
        let dir = r"D:\中文 空格";
        let quick = parse(&["--light", "--lite", dir]).unwrap();
        assert_eq!(quick["lite"], true);
        assert_eq!(quick["theme"], "light");
        assert_eq!(quick["path"], dir);
        assert_ne!(parse(&[dir]).unwrap()["lite"], true);
        assert!(parse(&["--lite", "relative"]).is_none());
        for invalid in [r"\\host\share", r"\\?\D:\foo", r"D:\foo\..\bar"] {
            assert!(parse(&[invalid]).is_none());
            assert!(parse(&["--lite", invalid]).is_none())
        }
    }
}
#[test]
#[cfg(windows)]
fn picker_inserts_one_path_and_never_shell_syntax() {
    use std::path::Path;
    let file = Path::new(r"D:\演示 程序\a & b.exe");
    let command = quoted_program(file).unwrap();
    let split = platform::split(&command).unwrap();
    assert_eq!(split, [file.as_os_str()]);
    for name in [r#"D:\wrong".exe"#, r"D:\test.cmd", "bad.exe", "D:\\a\n.exe"] {
        assert!(quoted_program(Path::new(name)).is_err())
    }
}
#[test]
#[cfg(windows)]
fn web_fallback_preserves_appearance_but_does_not_replay_an_action() {
    let state = json!({"entry":"launch","path":"example","page":"disk","tray":true,"theme":"dark"});
    let fallback = home_after_error(&state);
    assert_eq!(fallback["theme"], "dark");
    assert_eq!(fallback["tray"], true);
    assert_eq!(fallback["lite"], true);
    assert_eq!(fallback["web_error"], true);
    for key in ["path", "entry", "run", "bill"] {
        assert!(fallback.get(key).is_none());
    }
}
#[test]
fn only_the_embedded_origin_can_request_assets() {
    let respond = |uri: &str| resource(Request::get(uri).body(Vec::new()).unwrap());
    let page = respond(ENTRY);
    assert_eq!(page.status(), 200);
    assert_eq!(page.headers()["content-security-policy"], CSP);
    let html = std::str::from_utf8(page.body()).unwrap();
    for line in html
        .lines()
        .filter(|s| s.contains("src=\"/") || s.contains("href=\"/"))
    {
        let path = line.split("\"/").nth(1).unwrap().split('"').next().unwrap();
        assert_eq!(respond(&format!("{ENTRY}{path}")).status(), 200);
    }
    for invalid in [
        "taskfoot://other/app.js",
        "taskfoot://localhost/%2e%2e/etc",
        "taskfoot://localhost/test",
        "taskfoot://localhost/app.js?x",
    ] {
        assert_eq!(respond(invalid).status(), 404);
        assert!(!allowed(invalid));
    }
    assert!(allowed(ENTRY));
    assert!(!allowed("https://example.org/"));
    assert!(!allowed("file:///tmp/index.html"));
}

#[cfg(windows)]
#[test]
fn manual_rescan_tracks_allocations_but_rejects_another_root() {
    use std::fs;
    use taskfoot::disk::{Progress, directory_id};
    let parent = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target");
    directory_id(&parent).unwrap();
    let dir = parent.join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&dir).unwrap();
    let id = directory_id(&dir).unwrap();
    let file = dir.join("sample.tmp");
    fs::File::create_new(&file).unwrap().set_len(2048).unwrap();
    let scan = |p: &std::path::Path| platform::Browse::scan(p, &Progress::default()).unwrap().0;
    let old = scan(&dir);
    assert!(old.equivalent(&scan(&dir)));
    fs::OpenOptions::new()
        .write(true)
        .open(&file)
        .unwrap()
        .set_len(16384)
        .unwrap();
    let after = scan(&dir);
    let diff = old.compare(&after);
    assert_eq!(diff["logical"], -14336);
    assert_eq!(diff["rows"][0]["name"], "sample.tmp");
    assert!(!old.equivalent(&after));
    let nested = dir.join("tmp");
    fs::create_dir(&nested).unwrap();
    let different = old.compare(&scan(&nested));
    assert!(different["logical"].is_null() && different["allocated"].is_null());
    assert!(different["reason"].as_str().is_some());
    assert_eq!(directory_id(&dir).unwrap(), id);
    fs::remove_dir(nested).unwrap();
    fs::remove_file(file).unwrap();
    fs::remove_dir(&dir).unwrap();
}
