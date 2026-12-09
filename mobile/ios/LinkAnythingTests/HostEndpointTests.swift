import XCTest
@testable import LinkAnything

final class HostEndpointTests: XCTestCase {
    func testParseExplicitHTTPSWithFragmentToken() {
        let parsed = HostInputParser.parse("https://workstation.local:8484/#token=abc123")
        XCTAssertNotNil(parsed)
        XCTAssertEqual(parsed?.explicitScheme, true)
        XCTAssertEqual(parsed?.primaryURL.absoluteString, "https://workstation.local:8484#token=abc123")
        XCTAssertNil(parsed?.fallbackURL)
        XCTAssertEqual(parsed?.suggestedName, "workstation.local")
    }

    func testParseExplicitHTTP() {
        let parsed = HostInputParser.parse("http://studio-box.local:9000/")
        XCTAssertNotNil(parsed)
        XCTAssertEqual(parsed?.explicitScheme, true)
        XCTAssertEqual(parsed?.primaryURL.absoluteString, "http://studio-box.local:9000")
        XCTAssertNil(parsed?.fallbackURL)
    }

    func testParseBareHostDefaultsToPort8484AndBothSchemes() {
        let parsed = HostInputParser.parse("my-desktop.local")
        XCTAssertNotNil(parsed)
        XCTAssertEqual(parsed?.explicitScheme, false)
        XCTAssertEqual(parsed?.primaryURL.absoluteString, "https://my-desktop.local:8484")
        XCTAssertEqual(parsed?.fallbackURL?.absoluteString, "http://my-desktop.local:8484")
    }

    func testParseBareHostWithCustomPort() {
        let parsed = HostInputParser.parse("198.51.100.42:7777")
        XCTAssertNotNil(parsed)
        XCTAssertEqual(parsed?.explicitScheme, false)
        XCTAssertEqual(parsed?.primaryURL.absoluteString, "https://198.51.100.42:7777")
        XCTAssertEqual(parsed?.fallbackURL?.absoluteString, "http://198.51.100.42:7777")
    }

    func testParseJSONQRCodePayload() {
        let json = #"{"url":"https://studio-host.local:8484"}"#
        let parsed = HostInputParser.parse(json)
        XCTAssertNotNil(parsed)
        XCTAssertEqual(parsed?.primaryURL.absoluteString, "https://studio-host.local:8484")
        XCTAssertEqual(parsed?.explicitScheme, true)
    }

    func testParseCustomLinkAnythingScheme() {
        let parsed = HostInputParser.parse("link-anything://studio.local:8484?tls=1")
        XCTAssertNotNil(parsed)
        XCTAssertEqual(parsed?.primaryURL.scheme, "https")
        XCTAssertEqual(parsed?.primaryURL.host, "studio.local")
        XCTAssertEqual(parsed?.primaryURL.port, 8484)
    }

    func testParseBareIPv6Addresses() {
        let bare = HostInputParser.parse("2001:db8::10")
        XCTAssertEqual(bare?.primaryURL.absoluteString, "https://[2001:db8::10]:8484")
        XCTAssertEqual(bare?.fallbackURL?.absoluteString, "http://[2001:db8::10]:8484")

        let bracketed = HostInputParser.parse("[2001:db8::10]")
        XCTAssertEqual(bracketed?.primaryURL.absoluteString, "https://[2001:db8::10]:8484")
    }

    func testRejectInvalidInputs() {
        XCTAssertNil(HostInputParser.parse(""))
        XCTAssertNil(HostInputParser.parse("   "))
        XCTAssertNil(HostInputParser.parse("not a url at all"))
        XCTAssertNil(HostInputParser.parse("ftp://example.com:21"))
    }

    func testBonjourTXTParsing() {
        let txt = BonjourDiscoveryService.parseTXTDictionary([
            "host_id": "abc123def456",
            "name": "Studio Mac",
            "os": "macos",
            "tls": "1",
            "version": "0.6.0",
        ])
        XCTAssertEqual(txt.hostId, "abc123def456")
        XCTAssertEqual(txt.name, "Studio Mac")
        XCTAssertEqual(txt.os, .macos)
        XCTAssertTrue(txt.tls)
        XCTAssertEqual(txt.version, "0.6.0")
    }

    func testSHA256FingerprintFormatting() {
        let data = Data("link-anything-test-cert".utf8)
        let fp = TrustedCertificateStore.sha256Fingerprint(of: data)
        let components = fp.split(separator: ":")
        XCTAssertEqual(components.count, 32)
        XCTAssertTrue(components.allSatisfy { $0.count == 2 })
    }
}
