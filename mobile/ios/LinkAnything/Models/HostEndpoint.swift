import Foundation

enum HostOS: String, Codable, Hashable, Sendable {
    case macos
    case windows
    case linux
    case other

    init(rawInsensitive value: String?) {
        switch value?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "macos", "darwin", "osx":
            self = .macos
        case "windows", "win32", "win":
            self = .windows
        case "linux":
            self = .linux
        default:
            self = .other
        }
    }

    var displayName: String {
        switch self {
        case .macos: return "macOS"
        case .windows: return "Windows"
        case .linux: return "Linux"
        case .other: return "Host"
        }
    }

    var sfSymbol: String {
        switch self {
        case .macos: return "laptopcomputer"
        case .windows: return "desktopcomputer"
        case .linux: return "terminal"
        case .other: return "display"
        }
    }
}

struct HostEndpoint: Identifiable, Codable, Hashable, Sendable {
    static let defaultPort = 8484

    var id: String
    var name: String
    var urlString: String
    var os: HostOS
    var version: String?
    var tls: Bool
    var hostId: String?
    var pinned: Bool
    var lastConnectedAt: Date?

    init(
        id: String = UUID().uuidString,
        name: String,
        urlString: String,
        os: HostOS = .other,
        version: String? = nil,
        tls: Bool? = nil,
        hostId: String? = nil,
        pinned: Bool = false,
        lastConnectedAt: Date? = nil
    ) {
        self.id = id
        self.name = name
        self.urlString = urlString
        self.os = os
        self.version = version
        self.tls = tls ?? urlString.lowercased().hasPrefix("https://")
        self.hostId = hostId
        self.pinned = pinned
        self.lastConnectedAt = lastConnectedAt
    }

    var url: URL? {
        URL(string: urlString)
    }

    /// Canonical origin key used to deduplicate saved hosts (`scheme://host:port`).
    var originKey: String {
        guard let components = URLComponents(string: urlString),
              let scheme = components.scheme?.lowercased(),
              let host = components.host?.lowercased()
        else {
            return urlString.lowercased()
        }
        let port = components.port ?? (scheme == "https" ? 443 : 80)
        return "\(scheme)://\(host):\(port)"
    }

    var displayAddress: String {
        guard let components = URLComponents(string: urlString),
              let host = components.host
        else {
            return urlString
        }
        let scheme = components.scheme?.lowercased() ?? (tls ? "https" : "http")
        if let port = components.port {
            return "\(scheme)://\(host):\(port)"
        }
        return "\(scheme)://\(host)"
    }
}

struct NormalizedHostInput: Equatable, Sendable {
    let primaryURL: URL
    let fallbackURL: URL?
    let explicitScheme: Bool
    let suggestedName: String
}

enum HostInputParser {
    /// Normalizes a user-typed host address or scanned QR payload into valid Link Anything URL(s).
    /// Supports:
    /// - Full URLs (`http://host:8484`, `https://host:8484/#token=...`)
    /// - Bare hostnames / IPs (`my-desktop.local`, `my-desktop.local:8484`, `[::1]:8484`)
    /// - JSON QR payloads containing a `"url"` field
    /// - Custom `link-anything://` URIs
    static func parse(_ rawInput: String, defaultPort: Int = HostEndpoint.defaultPort) -> NormalizedHostInput? {
        let trimmed = rawInput.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }

        // Handle JSON QR payloads if provided
        if trimmed.hasPrefix("{"), let data = trimmed.data(using: .utf8),
           let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
           let urlField = json["url"] as? String {
            return parse(urlField, defaultPort: defaultPort)
        }

        // Handle custom link-anything:// URI scheme
        if trimmed.lowercased().hasPrefix("link-anything://") {
            let remainder = String(trimmed.dropFirst("link-anything://".count))
            if var comps = URLComponents(string: "http://\(remainder)") {
                let isTLS = comps.queryItems?.contains(where: { $0.name == "tls" && ($0.value == "1" || $0.value == "true") }) ?? false
                comps.scheme = isTLS ? "https" : "http"
                if comps.port == nil {
                    comps.port = defaultPort
                }
                if let url = comps.url, let host = comps.host, !host.isEmpty {
                    return NormalizedHostInput(
                        primaryURL: sanitizeTrailingSlash(url),
                        fallbackURL: nil,
                        explicitScheme: true,
                        suggestedName: host
                    )
                }
            }
        }

        // Explicit http:// or https://
        let lower = trimmed.lowercased()
        if lower.hasPrefix("http://") || lower.hasPrefix("https://") {
            guard var comps = URLComponents(string: trimmed),
                  let host = comps.host, !host.isEmpty
            else {
                return nil
            }
            comps.scheme = comps.scheme?.lowercased()
            guard let url = comps.url else { return nil }
            return NormalizedHostInput(
                primaryURL: sanitizeTrailingSlash(url),
                fallbackURL: nil,
                explicitScheme: true,
                suggestedName: host
            )
        }

        // Bare host / IP / host:port — reject strings containing whitespace or unknown schemes
        guard !trimmed.contains(where: { $0.isWhitespace }) else { return nil }
        if let schemeRange = trimmed.range(of: "://") {
            let unknownScheme = String(trimmed[..<schemeRange.lowerBound]).lowercased()
            if unknownScheme != "http" && unknownScheme != "https" {
                return nil
            }
        }

        let hostCandidate: String
        if trimmed.contains(":") && !trimmed.hasPrefix("[") {
            // Distinguish host:port vs raw IPv6 address (multiple colons)
            let colonCount = trimmed.filter { $0 == ":" }.count
            if colonCount > 1 {
                hostCandidate = "[\(trimmed)]:\(defaultPort)"
            } else {
                hostCandidate = trimmed
            }
        } else {
            hostCandidate = trimmed
        }

        guard var httpsComps = URLComponents(string: "https://\(hostCandidate)"),
              let host = httpsComps.host, !host.isEmpty
        else {
            return nil
        }

        if httpsComps.port == nil {
            httpsComps.port = defaultPort
        }

        var httpComps = httpsComps
        httpComps.scheme = "http"

        guard let httpsURL = httpsComps.url, let httpURL = httpComps.url else {
            return nil
        }

        return NormalizedHostInput(
            primaryURL: sanitizeTrailingSlash(httpsURL),
            fallbackURL: sanitizeTrailingSlash(httpURL),
            explicitScheme: false,
            suggestedName: host
        )
    }

    private static func sanitizeTrailingSlash(_ url: URL) -> URL {
        guard var comps = URLComponents(url: url, resolvingAgainstBaseURL: false) else {
            return url
        }
        if comps.path == "/" {
            comps.path = ""
        }
        return comps.url ?? url
    }
}
