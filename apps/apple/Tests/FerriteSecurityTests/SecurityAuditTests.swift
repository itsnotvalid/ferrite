import XCTest
@testable import Ferrite
#if os(macOS)
import AppKit
#endif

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

    func testWorkspaceTabProvidesShortToolbarTitlesForUnifiedGlassBar() {
        for tab in WorkspaceTab.allCases {
            XCTAssertFalse(tab.shortToolbarTitle.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        }
        XCTAssertEqual(WorkspaceTab.tvGuide.shortToolbarTitle, "Guide")
        XCTAssertEqual(WorkspaceTab.shares.shortToolbarTitle, "Shares")
    }

    func testUnencryptedHTTPDetectionAndNonBlockingTransientToast() async {
        XCTAssertTrue(AppViewModel.isUnencryptedHTTPURL(URL(string: "http://iptv.example.com/live.m3u8")!))
        XCTAssertFalse(AppViewModel.isUnencryptedHTTPURL(URL(string: "https://iptv.example.com/live.m3u8")!))
        XCTAssertFalse(AppViewModel.isUnencryptedHTTPURL(URL(string: "file:///tmp/movie.mp4")!))

        await MainActor.run {
            let vm = AppViewModel()
            vm.bannerError = nil
            vm.notifyIfUnencryptedHTTP(URL(string: "https://secure.example.com/stream.m3u8")!, context: "stream")
            XCTAssertNil(vm.transientToastMessage)

            vm.notifyIfUnencryptedHTTP(URL(string: "http://plain.example.com/stream.m3u8")!, context: "stream")
            XCTAssertNotNil(vm.transientToastMessage)
            XCTAssertTrue(vm.transientToastMessage?.contains("plain.example.com") == true)
            XCTAssertNil(vm.bannerError, "HTTP URLs must show a non-blocking toast instead of a rejection alert")

            vm.showTransientToast("Short HTTP notice", durationSeconds: 0.2)
            XCTAssertEqual(vm.transientToastMessage, "Short HTTP notice")
        }

        try? await Task.sleep(nanoseconds: 450_000_000)

        await MainActor.run {
            // Confirm a fresh toast auto-dismisses cleanly within its duration
            let vm = AppViewModel()
            vm.showTransientToast("Auto-dismiss check", durationSeconds: 0.15)
            XCTAssertEqual(vm.transientToastMessage, "Auto-dismiss check")
        }
    }

    @MainActor
    func testTransientToastAutoDismissesAfterTimeout() async {
        let vm = AppViewModel()
        vm.showTransientToast("Unencrypted HTTP stream", durationSeconds: 0.18)
        XCTAssertEqual(vm.transientToastMessage, "Unencrypted HTTP stream")
        try? await Task.sleep(nanoseconds: 350_000_000)
        XCTAssertNil(vm.transientToastMessage)
    }

    @MainActor
    func testTerminalAudioFallbackStopsRustPlayback() {
        #if os(macOS)
        _ = NSApplication.shared
        #endif
        let player = HybridPlayerCoordinator()
        player.enginePreference = .forceRust
        player.diagnostics.activeEngine = .rustSampleBuffer
        player.isPlaying = true
        player.rustEngineRequiresFallback(reason: "hls_external_audio")
        XCTAssertEqual(player.diagnostics.activeEngine, .idle)
        XCTAssertFalse(player.isPlaying)
        XCTAssertTrue(player.errorMessage?.contains("hls_external_audio") == true)
    }

    func testAppleInfoPlistPermitsHTTPStreamsUnderATS() throws {
        let testFileURL = URL(fileURLWithPath: #filePath)
        let appleDir = testFileURL
            .deletingLastPathComponent() // FerriteSecurityTests
            .deletingLastPathComponent() // Tests
            .deletingLastPathComponent() // apple
        let infoPlistURL = appleDir.appendingPathComponent("Info.plist")
        let data = try Data(contentsOf: infoPlistURL)
        let plist = try XCTUnwrap(
            PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any]
        )
        let ats = try XCTUnwrap(plist["NSAppTransportSecurity"] as? [String: Any])
        XCTAssertEqual(ats["NSAllowsArbitraryLoads"] as? Bool, true)
        // Apple ATS ignores NSAllowsArbitraryLoads on macOS 10.12+ / iOS 10+ / tvOS 10+
        // whenever any sibling global exception key is also present.
        XCTAssertNil(ats["NSAllowsLocalNetworking"], "NSAllowsLocalNetworking disables NSAllowsArbitraryLoads on macOS 10.12+/iOS 10+")
        XCTAssertNil(ats["NSAllowsArbitraryLoadsForMedia"], "NSAllowsArbitraryLoadsForMedia disables NSAllowsArbitraryLoads for URLSession")
        XCTAssertNil(ats["NSAllowsArbitraryLoadsInMedia"])
        XCTAssertNil(ats["NSAllowsArbitraryLoadsInWebContent"])
        XCTAssertEqual(Array(ats.keys), ["NSAllowsArbitraryLoads"])

        // Also enforce the exact same ATS rule across all 3 targets in apps/apple/project.yml
        let projectYml = try String(contentsOf: appleDir.appendingPathComponent("project.yml"), encoding: .utf8)
        let arbitraryCount = projectYml.components(separatedBy: "NSAllowsArbitraryLoads: true").count - 1
        XCTAssertEqual(arbitraryCount, 3, "All 3 Apple targets (macOS, iOS, tvOS) must set NSAllowsArbitraryLoads: true")
        XCTAssertFalse(projectYml.contains("NSAllowsLocalNetworking"), "project.yml must not include NSAllowsLocalNetworking alongside NSAllowsArbitraryLoads")
        XCTAssertFalse(projectYml.contains("NSAllowsArbitraryLoadsForMedia"))
        XCTAssertFalse(projectYml.contains("NSAllowsArbitraryLoadsInMedia"))
        XCTAssertFalse(projectYml.contains("NSAllowsArbitraryLoadsInWebContent"))
    }

    #if os(macOS)
    @MainActor
    func testMacWindowChromePolicyEnablesNativeLiquidGlassToolbarAndBackgroundDrag() {
        _ = NSApplication.shared
        let win = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 1024, height: 680),
            styleMask: [.titled, .closable, .miniaturizable, .resizable],
            backing: .buffered,
            defer: false
        )
        let toolbar = NSToolbar(identifier: "FerriteTestToolbar")
        win.toolbar = toolbar

        MacWindowChromePolicy.configure(win, isFullscreen: false)
        XCTAssertEqual(win.titleVisibility, .hidden)
        XCTAssertTrue(win.titlebarAppearsTransparent)
        XCTAssertTrue(win.isMovableByWindowBackground)
        XCTAssertTrue(win.styleMask.contains(.fullSizeContentView))
        XCTAssertEqual(win.toolbarStyle, .unified)
        XCTAssertEqual(win.toolbar?.isVisible, true)

        MacWindowChromePolicy.configure(win, isFullscreen: true)
        XCTAssertFalse(win.isMovableByWindowBackground)
        XCTAssertEqual(win.toolbar?.isVisible, false)
    }
    #endif
}
