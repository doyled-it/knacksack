use knacksack::https_marketplace::MarketplaceUrl;

#[test]
fn library_build_refuses_test_loopback_urls() {
    for url in [
        "http://127.0.0.1:8080/m.json",
        "http://[::1]/m.json",
        "https://127.0.0.1/m.json",
    ] {
        assert!(MarketplaceUrl::parse(url).is_err(), "{url}");
    }
    assert!(MarketplaceUrl::parse("https://example.org/m.json").is_ok());
}
