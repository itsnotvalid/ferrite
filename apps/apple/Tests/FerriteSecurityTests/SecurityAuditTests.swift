import XCTest
@testable import Ferrite

final class SecurityAuditTests: XCTestCase {
    func testESDSCookieDoesNotOverflowOnOversizedASC() {
        let oversized = [UInt8](repeating: 0x11, count: 300)
        let cookie = CMSampleBufferBuilder.buildMPEG4AudioESDSCookie(asc: oversized)
        // Clamped to 232 bytes + 25 wrapper bytes = 257 bytes
        XCTAssertEqual(cookie.count, 257)
        XCTAssertEqual(cookie[1], 255)
    }

    func testTvOSImportServerRejectsDuplicateConflictingContentLengthAndChunked() {
        let dupConflict = "POST / HTTP/1.1\r\nContent-Length: 10\r\nContent-Length: 20\r\n"
        XCTAssertEqual(LanRemoteImportServer.parseContentLength(dupConflict), -1)

        let chunked = "POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n"
        XCTAssertEqual(LanRemoteImportServer.parseContentLength(chunked), -1)

        let valid = "POST / HTTP/1.1\r\nContent-Length: 42\r\n"
        XCTAssertEqual(LanRemoteImportServer.parseContentLength(valid), 42)
    }

    func testTvOSImportServerEscapesBannerHTML() {
        let escaped = LanRemoteImportServer.escapeHTML("<img src=x onerror=alert(1)> & 'q'")
        XCTAssertEqual(escaped, "&lt;img src=x onerror=alert(1)&gt; &amp; &#39;q&#39;")
    }

    func testStreamProtocolFilterExposesM3U8AndTransportCodes() {
        XCTAssertEqual(StreamProtocolFilter.m3u8.code, "m3u8")
        XCTAssertEqual(StreamProtocolFilter.ts.code, "ts")
        XCTAssertEqual(StreamProtocolFilter.udpRtp.code, "udp_rtp")
        XCTAssertEqual(StreamProtocolFilter.catchup.code, "catchup")
    }

    func testHlsVariantOptionFormatsHdrAndBitrateSummary() {
        let opt = HlsVariantOption(
            height: 2160,
            width: 3840,
            maxBandwidth: 14_500_000,
            frameRate: 60.0,
            videoRange: "PQ",
            codecs: "hvc1.2.4.L153.B0,ec-3",
            label: "2160p"
        )
        XCTAssertEqual(opt.id, 2160)
        XCTAssertTrue(opt.displayTitle.contains("2160p"))
        XCTAssertTrue(opt.displayTitle.contains("PQ"))
        XCTAssertTrue(opt.displayTitle.contains("14.5 Mbps"))
    }
}
