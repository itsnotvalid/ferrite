// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import Foundation

public struct PlaylistSummary: Codable, Identifiable, Hashable, Sendable {
    public let id: Int64
    public let name: String
    public let sourceKind: String
    public let sourceUrl: String?
    public let epgUrl: String?
    public let maxConnections: Int
    public let channelCount: Int
    public let updatedAt: Int64
}

public struct GroupSummary: Codable, Identifiable, Hashable, Sendable {
    public var id: String { name }
    public let name: String
    public let channelCount: Int
}

public struct ChannelRecord: Codable, Identifiable, Hashable, Sendable {
    public let id: Int64
    public let playlistId: Int64
    public let name: String
    public let groupName: String
    public let tvgId: String?
    public let matchedEpgId: String?
    public let logoUrl: String?
    public let hasCatchup: Bool
    public let catchupDays: Int
    public var isFavorite: Bool
    public var preferredStreamIdx: Int
    public var activeUrl: String
    public let activeUserAgent: String?
    public let activeReferer: String?
    public let streamCount: Int
}

public struct StreamRoute: Codable, Identifiable, Hashable, Sendable {
    public var id: Int { index }
    public let index: Int
    public let url: String
    public let label: String?
    public let userAgent: String?
    public let referer: String?

    public var displayTitle: String {
        if let label, !label.isEmpty {
            return label
        }
        return "Line \(index + 1)"
    }
}

public struct XtreamApiUrls: Decodable, Sendable {
    public let authUrl: String
    public let categoriesUrl: String
    public let liveStreamsUrl: String
    public let xmltvUrl: String
}

public struct EpgImportSummary: Decodable, Sendable {
    public let channelsParsed: Int
    public let programmesImported: Int
    public let matchedChannels: Int
}

public struct NowPlayingItem: Codable, Identifiable, Hashable, Sendable {
    public var id: Int64 { channelId }
    public let channelId: Int64
    public let title: String
    public let subtitle: String?
    public let startTs: Int64
    public let stopTs: Int64
    public let nextTitle: String?
    public let nextStartTs: Int64?

    public func progress(at nowTs: Int64) -> Double {
        let span = Double(stopTs - startTs)
        guard span > 0 else { return 0 }
        return min(1.0, max(0.0, Double(nowTs - startTs) / span))
    }
}

public struct ChannelProgrammeRecord: Codable, Identifiable, Hashable, Sendable {
    public let id: Int64
    public let startTs: Int64
    public let stopTs: Int64
    public let title: String
    public let subtitle: String?
    public let description: String?
    public let category: String?
    public let isLive: Bool
    public let catchupUrl: String?

    public var startDate: Date { Date(timeIntervalSince1970: TimeInterval(startTs)) }
    public var stopDate: Date { Date(timeIntervalSince1970: TimeInterval(stopTs)) }
}

public struct ProgrammeSearchHit: Codable, Identifiable, Hashable, Sendable {
    public var id: Int64 { programmeId }
    public let programmeId: Int64
    public let channelId: Int64
    public let channelName: String
    public let groupName: String
    public let startTs: Int64
    public let stopTs: Int64
    public let title: String
    public let subtitle: String?
    public let category: String?
    public let isLive: Bool
    public let catchupUrl: String?

    public var startDate: Date { Date(timeIntervalSince1970: TimeInterval(startTs)) }
    public var stopDate: Date { Date(timeIntervalSince1970: TimeInterval(stopTs)) }
}

public struct CatchupPlaybackContext: Equatable, Sendable {
    public let programmeId: Int64
    public let title: String
    public let startTs: Int64
    public let stopTs: Int64
    public let catchupUrl: String
}

public struct HlsSegmentItem: Decodable, Sendable {
    public let sequence: UInt64
    public let uri: String
    public let duration: Double
    public let discontinuity: Bool
}

public enum StreamProtocolFilter: String, CaseIterable, Identifiable, Sendable {
    case all = "All"
    case m3u8 = "M3U8 / HLS"
    case ts = "MPEG-TS"
    case udpRtp = "UDP / RTP"
    case catchup = "Catch-up"
    case multiRoute = "Multi-Line"

    public var id: String { rawValue }

    public var code: String {
        switch self {
        case .all: return "all"
        case .m3u8: return "m3u8"
        case .ts: return "ts"
        case .udpRtp: return "udp_rtp"
        case .catchup: return "catchup"
        case .multiRoute: return "multi_route"
        }
    }

    public var systemImage: String {
        switch self {
        case .all: return "square.grid.2x2"
        case .m3u8: return "waveform.badge.magnifyingglass"
        case .ts: return "antenna.radiowaves.left.and.right"
        case .udpRtp: return "network"
        case .catchup: return "clock.arrow.circlepath"
        case .multiRoute: return "arrow.triangle.branch"
        }
    }
}

public struct HlsVariantOption: Codable, Identifiable, Equatable, Hashable, Sendable {
    public var id: Int { height }
    public let height: Int
    public let width: Int?
    public let maxBandwidth: UInt64
    public let frameRate: Double?
    public let videoRange: String
    public let codecs: String?
    public let label: String

    public var displayTitle: String {
        var parts = [label]
        if videoRange != "SDR" && !videoRange.isEmpty {
            parts.append(videoRange)
        }
        if maxBandwidth > 0 {
            parts.append(String(format: "%.1f Mbps", Double(maxBandwidth) / 1_000_000.0))
        }
        return parts.joined(separator: " · ")
    }
}

public struct StreamFormatStatsRecord: Decodable, Sendable {
    public let incomingVideoCodec: String
    public let incomingAudioCodec: String
    public let incomingCodec: String
    public let playbackVideoFormat: String
    public let playbackAudioFormat: String
    public let playbackFormat: String
}

public struct HlsIngestResponse: Decodable, Sendable {
    public let kind: String
    public let uri: String?
    public let bandwidth: UInt64?
    public let width: UInt32?
    public let height: UInt32?
    public let codecs: String?
    public let resolutionLabel: String?
    public let videoRange: String?
    public let audioGroup: String?
    public let audioUri: String?
    public let hasExternalAudio: Bool?
    public let reason: String?
    public let targetDuration: Double?
    public let isEndlist: Bool?
    public let initMapUri: String?
    public let segments: [HlsSegmentItem]?
}

public enum EnginePreference: String, CaseIterable, Identifiable, Sendable {
    case autoHybrid = "Auto (Hybrid)"
    case forceRust = "Force Rust Core"
    case forceAVPlayer = "Force AVPlayer"
    case mpv = "libmpv (IINA-style)"

    public var id: String { rawValue }

    public var code: String {
        switch self {
        case .autoHybrid: return "auto"
        case .forceRust: return "rust"
        case .forceAVPlayer: return "native_fallback"
        case .mpv: return "mpv"
        }
    }

    public static func fromCode(_ raw: String) -> EnginePreference {
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "rust", "force_rust": return .forceRust
        case "native_fallback", "avplayer", "exoplayer": return .forceAVPlayer
        case "mpv", "libmpv": return .mpv
        default: return .autoHybrid
        }
    }
}

public enum HdrModePreference: String, CaseIterable, Identifiable, Sendable {
    case auto = "Auto HDR / EDR"
    case preferDolbyVision = "Prefer Dolby Vision"
    case preferHdr10 = "Prefer HDR10 / PQ"
    case preferHlg = "Prefer HLG"
    case forceSdr = "Force SDR"

    public var id: String { rawValue }

    public var code: String {
        switch self {
        case .auto:
            return "auto"
        case .preferDolbyVision:
            return "dolby_vision"
        case .preferHdr10:
            return "hdr10"
        case .preferHlg:
            return "hlg"
        case .forceSdr:
            return "sdr"
        }
    }

    public static func fromCode(_ raw: String) -> HdrModePreference {
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "dolby_vision", "dv", "dovi":
            return .preferDolbyVision
        case "hdr10", "hdr10+", "pq":
            return .preferHdr10
        case "hlg":
            return .preferHlg
        case "sdr", "force_sdr":
            return .forceSdr
        default:
            return .auto
        }
    }
}

public enum DecodeModePreference: String, CaseIterable, Identifiable, Sendable {
    case auto = "Auto (HW → SW)"
    case hardware = "Hardware (VideoToolbox)"
    case software = "Software (CPU)"

    public var id: String { rawValue }

    public var code: String {
        switch self {
        case .auto: return "auto"
        case .hardware: return "hardware"
        case .software: return "software"
        }
    }

    public var shortBadge: String {
        switch self {
        case .auto: return "HW Auto"
        case .hardware: return "HW"
        case .software: return "SW"
        }
    }

    public static func fromCode(_ raw: String) -> DecodeModePreference {
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "hardware", "hw": return .hardware
        case "software", "sw", "cpu": return .software
        default: return .auto
        }
    }
}

public enum IpStackPreference: String, CaseIterable, Identifiable, Sendable {
    case auto = "Auto (Happy Eyeballs v6/v4)"
    case preferIpv6 = "Prefer IPv6"
    case preferIpv4 = "Prefer IPv4"
    case ipv4Only = "IPv4 Only"
    case ipv6Only = "IPv6 Only"

    public var id: String { rawValue }

    public var code: String {
        switch self {
        case .auto: return "auto"
        case .preferIpv6: return "prefer_ipv6"
        case .preferIpv4: return "prefer_ipv4"
        case .ipv4Only: return "ipv4_only"
        case .ipv6Only: return "ipv6_only"
        }
    }

    public static func fromCode(_ raw: String) -> IpStackPreference {
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "prefer_ipv6": return .preferIpv6
        case "prefer_ipv4": return .preferIpv4
        case "ipv4_only", "ipv4", "v4": return .ipv4Only
        case "ipv6_only", "ipv6", "v6": return .ipv6Only
        default: return .auto
        }
    }
}

public enum ProxyModePreference: String, CaseIterable, Identifiable, Sendable {
    case off = "Direct (Proxy Off)"
    case smart = "Smart Split-Proxy"
    case all = "Global Proxy (All Traffic)"

    public var id: String { rawValue }

    public var code: String {
        switch self {
        case .off: return "off"
        case .smart: return "smart"
        case .all: return "all"
        }
    }

    public static func fromCode(_ raw: String) -> ProxyModePreference {
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "smart", "auto", "split": return .smart
        case "all", "global", "on": return .all
        default: return .off
        }
    }
}

public struct AudioTrackItem: Codable, Identifiable, Equatable, Hashable, Sendable {
    public var id: Int { index }
    public let index: Int
    public let pid: UInt16
    public let codecId: UInt32
    public let codec: String
    public let language: String?
    public let isAtmos: Bool

    public var displayTitle: String {
        let lang = (language?.isEmpty == false) ? language!.uppercased() : "Track \(index + 1)"
        return "\(lang) · \(codec)"
    }
}

public struct AudioTrackListResponse: Decodable, Sendable {
    public let selectedIndex: Int
    public let tracks: [AudioTrackItem]
}

public struct SubtitleTrackItem: Codable, Identifiable, Equatable, Hashable, Sendable {
    public var id: Int { index }
    public let index: Int
    public let pid: UInt16
    public let formatId: UInt32
    public let format: String
    public let language: String?
    public let label: String
    public let hearingImpaired: Bool
    public let teletextPage: UInt16?

    public var displayTitle: String {
        if let lang = language, !lang.isEmpty, !label.lowercased().contains(lang.lowercased()) {
            return "\(lang.uppercased()) · \(label)"
        }
        return label
    }
}

public struct SubtitleTrackListResponse: Decodable, Sendable {
    public let selectedIndex: Int
    public let tracks: [SubtitleTrackItem]
}

public struct SubtitleCueItem: Decodable, Sendable {
    public let startMs: Int64
    public let endMs: Int64
    public let startPts90k: Int64
    public let endPts90k: Int64
    public let text: String
    public let format: String
}

public struct HlsSubtitleRenditionItem: Decodable, Sendable {
    public let groupId: String
    public let name: String
    public let language: String?
    public let isDefault: Bool
    public let isForced: Bool
    public let uri: String
}

public struct SmartRouteSelectionResponse: Decodable, Sendable {
    public let selectedIndex: Int
    public let url: String
    public let label: String?
    public let userAgent: String?
    public let referer: String?
    public let viaProxy: Bool
    public let proxyUrl: String?
    public let ipFamily: String
    public let ipStackMode: String
    public let proxyMode: String
    public let latencyMs: UInt64
}

public struct SmartRouteFailoverResponse: Decodable, Sendable {
    public let selectedIndex: Int
    public let url: String?
    public let label: String?
    public let userAgent: String?
    public let referer: String?
}

public struct CastDeviceItem: Codable, Identifiable, Equatable, Hashable, Sendable {
    public let id: String
    public let name: String
    public let protocolCode: String
    public let protocolName: String
    public let model: String?
    public let host: String
    public let port: UInt16
    public let controlUrl: String?

    enum CodingKeys: String, CodingKey {
        case id, name, protocolName, model, host, port, controlUrl
        case protocolCode = "protocol"
    }
}

public struct CastSessionRecord: Codable, Equatable, Sendable {
    public var active: Bool = false
    public var deviceId: String?
    public var deviceName: String?
    public var protocolCode: String?
    public var streamUrl: String?
    public var title: String?
    public var isPlaying: Bool = false
    public var volume: Float = 1.0
    public var isMuted: Bool = false

    public init() {}

    enum CodingKeys: String, CodingKey {
        case active, deviceId, deviceName, streamUrl, title, isPlaying, volume, isMuted
        case protocolCode = "protocol"
    }
}

public struct CastDiscoverResponse: Decodable, Sendable {
    public let devices: [CastDeviceItem]
    public let session: CastSessionRecord
}

public enum ActiveEngineKind: String, Sendable {
    case idle = "IDLE"
    case rustSampleBuffer = "RUST CORE"
    case avPlayer = "AVPLAYER"
}

public struct PlaybackDiagnostics: Sendable {
    public var activeEngine: ActiveEngineKind = .idle
    public var fallbackReason: String?
    public var videoCodec: String = "—"
    public var incomingCodec: String = "—"
    public var playbackFormat: String = "—"
    public var decodeBackendBadge: String = "HW"
    public var decoderName: String = "—"
    public var width: UInt32 = 0
    public var height: UInt32 = 0
    public var fps: Double = 0
    public var bitDepth: UInt8 = 0
    public var isInterlaced: Bool = false
    public var usingMetalDeinterlacer: Bool = false
    public var hdrBadge: String = ""
    public var audioSummary: String = "—"
    public var audioCodec: String = ""
    public var audioChannels: String = ""
    public var audioSampleRateHz: Int = 0
    public var networkBadge: String = ""
    public var playbackRate: Float = 1.0
    public var bufferedMs: Double = 0
    public var bitrateMbps: Double = 0
    public var tsPackets: UInt64 = 0
    public var ccDiscontinuities: UInt64 = 0
    public var droppedFrames: Int = 0
    public var cpuPercent: Double = 0
    public var memoryMb: Double = 0
    public var vramMb: Double?
    public var startupLatencyMs: Double?

    public var resolutionSummary: String {
        guard width > 0 && height > 0 else { return "—" }
        let scan = isInterlaced ? (usingMetalDeinterlacer ? "i→p Metal" : "i") : "p"
        let fpsPart = fps >= 1.0 ? String(format: "@%.2ffps", fps).replacingOccurrences(of: ".00fps", with: "fps") : ""
        let depthPart = bitDepth > 0 ? " · \(bitDepth)-bit" : ""
        let hdrPart = !hdrBadge.isEmpty ? " · \(hdrBadge)" : " · SDR"
        return "\(width)×\(height)\(scan)\(fpsPart)\(depthPart)\(hdrPart)"
    }

    public var formattedAudioSpec: String {
        if !audioCodec.isEmpty {
            var parts = [audioCodec]
            if !audioChannels.isEmpty { parts.append(audioChannels) }
            if audioSampleRateHz > 0 {
                parts.append(String(format: "%.1f kHz", Double(audioSampleRateHz) / 1000.0))
            }
            return parts.joined(separator: " · ")
        }
        return audioSummary
    }

    public var effectiveIncomingCodec: String {
        if !incomingCodec.isEmpty && incomingCodec != "—" {
            return incomingCodec
        }
        let v = (videoCodec.isEmpty || videoCodec == "—" || videoCodec == "Apple AVPlayer") ? "" : videoCodec
        let a = !audioCodec.isEmpty ? audioCodec : ((audioSummary != "—" && !audioSummary.isEmpty) ? (audioSummary.components(separatedBy: " · ").first ?? "") : "")
        if !v.isEmpty && !a.isEmpty { return "\(v) + \(a)" }
        if !v.isEmpty { return v }
        if !a.isEmpty { return a }
        return "—"
    }

    public var effectivePlaybackFormat: String {
        if !playbackFormat.isEmpty && playbackFormat != "—" {
            return playbackFormat
        }
        var parts: [String] = []
        if width > 0 && height > 0 {
            let pix = bitDepth >= 10 ? "P010 10-bit" : "NV12 8-bit"
            let color = !hdrBadge.isEmpty ? "BT.2020 \(hdrBadge)" : "BT.709 SDR"
            parts.append("\(pix) \(color)")
        }
        if !audioChannels.isEmpty || audioSampleRateHz > 0 {
            var aud = "PCM"
            if !audioChannels.isEmpty { aud += " \(audioChannels)" }
            if audioSampleRateHz > 0 {
                aud += String(format: " %.1fkHz", Double(audioSampleRateHz) / 1000.0)
            }
            parts.append(aud)
        } else if audioSummary != "—" && !audioSummary.isEmpty {
            parts.append("PCM · \(audioSummary)")
        }
        return parts.isEmpty ? "—" : parts.joined(separator: " · ")
    }

    public var systemUsageSummary: String {
        let base = String(format: "CPU %.1f%% · RAM %.0f MB", cpuPercent, memoryMb)
        if let vram = vramMb, vram > 0.1 {
            return String(format: "%@ · VRAM %.0f MB", base, vram)
        }
        return base
    }
}

public enum SubtitleStylePreset: String, CaseIterable, Identifiable, Sendable {
    case boxed
    case outline
    case shadow
    case cinema

    public var id: String { rawValue }
    public var displayName: String {
        switch self {
        case .boxed: return "Boxed"
        case .outline: return "Outline"
        case .shadow: return "Drop Shadow"
        case .cinema: return "Cinema Bar"
        }
    }
}

public enum SubtitleFontFamilyOption: String, CaseIterable, Identifiable, Sendable {
    case system
    case sans
    case serif
    case mono

    public var id: String { rawValue }
    public var displayName: String {
        switch self {
        case .system: return "System"
        case .sans: return "Sans-Serif"
        case .serif: return "Serif"
        case .mono: return "Monospace"
        }
    }
}

public enum SubtitlePositionOption: String, CaseIterable, Identifiable, Sendable {
    case bottom
    case middle
    case top

    public var id: String { rawValue }
    public var displayName: String {
        switch self {
        case .bottom: return "Bottom"
        case .middle: return "Middle"
        case .top: return "Top"
        }
    }
}

public enum SubtitleColorPreset: String, CaseIterable, Identifiable, Sendable {
    case white = "#FFFFFF"
    case yellow = "#FFE042"
    case cyan = "#66E8FF"
    case green = "#7DFF8C"
    case orange = "#FFAD42"
    case magenta = "#FF85E8"

    public var id: String { rawValue }
    public var displayName: String {
        switch self {
        case .white: return "White"
        case .yellow: return "Yellow"
        case .cyan: return "Cyan"
        case .green: return "Green"
        case .orange: return "Amber"
        case .magenta: return "Magenta"
        }
    }
}

public struct AppSettingsRecord: Codable, Equatable, Sendable {
    public var mcpEnabled: Bool
    public var mcpPort: Int
    public var mcpAllowLan: Bool
    public var mcpAuthEnabled: Bool?
    public var mcpAuthToken: String?
    public var enginePreference: String
    public var hdrPreference: String?
    public var preferredAudioLanguage: String?
    public var defaultVolume: Float
    public var liveSnapshotsEnabled: Bool
    public var showDiagnosticsHud: Bool
    public var targetBufferMs: Int
    public var customUserAgent: String?
    public var decodeMode: String?
    public var backgroundPlayOffscreen: Bool?
    public var subtitlesEnabled: Bool?
    public var preferredSubtitleLanguage: String?
    public var subtitleDelayMs: Int?
    public var subtitleScale: Float?
    public var subtitleBgOpacity: Float?
    public var subtitleColor: String?
    public var subtitleStyle: String?
    public var subtitleFontFamily: String?
    public var subtitleBold: Bool?
    public var subtitlePosition: String?
    public var ipStackMode: String?
    public var smartRoutingEnabled: Bool?
    public var proxyMode: String?
    public var proxyUrl: String?
    public var noProxy: String?
    public var hlsMaxHeight: Int?
    public var sidebarWidth: Int?
}

public struct McpCommandRecord: Decodable, Sendable {
    public let cmd: String
    public let channelId: Int64?
    public let routeIndex: Int?
    public let slot: Int?
    public let action: String?
    public let volume: Double?
    public let muted: Bool?
    public let enginePreference: String?
    public let hdrPreference: String?
    public let decodeMode: String?
    public let backgroundPlayOffscreen: Bool?
    public let subtitlesEnabled: Bool?
    public let subtitleTrackIndex: Int?
    public let subtitleDelayMs: Int?
    public let audioTrackIndex: Int?
    public let multiViewEnabled: Bool?
    public let focusedSlot: Int?
    public let showDiagnosticsHud: Bool?
    public let showEpg: Bool?
    public let startTs: Int64?
    public let stopTs: Int64?
    public let title: String?
    public let catchupUrl: String?
    public let name: String?
    public let url: String?
    public let epgUrl: String?
    public let serverUrl: String?
    public let username: String?
    public let password: String?
    public let playlistId: Int64?
    public let positionMs: Int64?
    public let deltaMs: Int64?
    public let speed: Double?
    public let hlsMaxHeight: Int?
    public let playbackSpeed: Double?
    public let settings: AppSettingsRecord?
}

public struct McpPlayerStatusPayload: Encodable, Sendable {
    public let isPlaying: Bool
    public let isMuted: Bool
    public let volume: Float
    public let enginePreference: String
    public let hdrPreference: String
    public let activeEngine: String
    public let multiViewEnabled: Bool
    public let focusedSlot: Int
    public let showDiagnosticsHud: Bool
    public let showEpg: Bool
    public let currentChannelId: Int64?
    public let currentChannelName: String?
    public let currentGroupName: String?
    public let currentStreamUrl: String?
    public let activeRouteIndex: Int
    public let catchupTitle: String?
    public let bitrateMbps: Double
    public let resolution: String?
    public let hdrFormat: String?
    public let audioCodec: String?
    public let audioTrackIndex: Int
    public let activeTab: String
    public let isFullscreen: Bool
    public let playbackSpeed: Float
    public let positionMs: Int64
    public let durationMs: Int64
    public let hlsMaxHeight: Int
    public let incomingCodec: String?
    public let playbackFormat: String?
    public let currentMediaItemId: Int64?
}
