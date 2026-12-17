use super::*;
use Language::English;

#[test]
fn paste_url_replaces_credentials_and_preserves_bypass_list() {
    let mut form = Endpoint::default();
    form.select(Bypass);
    assert!(form.insert(".example.org"));
    form.select(Host);
    assert!(form.insert("SOCKS5H://a%40b:p%3A%2F%20%23%25@[::1]"));
    assert!(form.auth_open);
    assert_eq!(form.value(User), "a@b");
    assert_eq!(form.value(Password), "p:/ #%");
    assert_eq!(form.value(Host), "::1");
    assert_eq!(form.preview(), Some(("socks5h://[::1]:1080".into(), true)));
    assert_eq!(
        form.url(English).unwrap().as_str(),
        "socks5h://a%40b:p%3A%2F%20%23%25@[::1]:1080"
    );
    for (scheme, port) in [("http", "80"), ("https", "443"), ("socks5", "1080")] {
        assert!(form.insert(&format!("{scheme}://localhost/")));
        assert_eq!(form.value(Port), port);
        assert!(!form.auth_open && !form.has_auth());
        assert_eq!(form.value(Bypass), ".example.org");
    }
}

#[test]
fn invalid_paste_never_displays_credentials_or_resaves_old_server() {
    let mut form = Endpoint::default();
    form.select(Host);
    form.insert("http://localhost:7897");
    form.mark_saved();
    for bad in [
        "ftp://test:example@host",
        "http://test:example@host:65536",
        "test:example@host",
    ] {
        assert!(form.insert(bad));
        assert!(form.changed() && form.preview().is_none() && form.rule(English).is_err());
        assert_eq!(form.value(Host), "localhost");
        assert!(!form.input_error(English).unwrap().contains("example"));
    }
    form.insert("http://localhost:7897");
    assert!(!form.changed());
    form.select(Port);
    form.insert("123456");
    assert!(form.preview().is_none());
    form.insert(" 12-34 ");
    assert_eq!(form.value(Port), "1234");
    assert!(form.rule(English).is_ok());
}

#[test]
fn copy_changes_destination_but_not_its_baseline_and_clears_test_state() {
    let rule = Proxy::custom("https://localhost:3210", ".example.org", English).unwrap();
    let mut to = Endpoint::from_rule(&rule, English).unwrap();
    let mut from = Endpoint::default();
    from.select(Host);
    from.insert("socks5://localhost:9810");
    to.feedback = Feedback::Reachable(2);
    to.copy_from(&from);
    assert_eq!(to.feedback, Feedback::Idle);
    assert!(to.changed());
    let copy = Endpoint::from_rule(&to.rule(English).unwrap(), English).unwrap();
    assert_eq!(from.preview(), copy.preview());
    assert!(!copy.changed());
    to.copy_from(&Endpoint::from_rule(&rule, English).unwrap());
    assert!(!to.changed());
    to.feedback = Feedback::Checking(uuid::Uuid::new_v4());
    to.select(Password);
    to.insert("示例 /@");
    assert_eq!(to.feedback, Feedback::Idle);
    assert_eq!(to.lines[Password as usize].cursor_chars(), 5);
    assert!(
        to.url(English)
            .unwrap()
            .contains("%E7%A4%BA%E4%BE%8B%20%2F%40")
    );
}
