import Foundation

struct TrustedCertificate: Identifiable, Codable, Hashable, Sendable {
    var id: String { hostKey }
    let hostKey: String
    let host: String
    let port: Int
    let commonName: String
    let sha256Fingerprint: String
    let trustedAt: Date

    var shortFingerprint: String {
        let parts = sha256Fingerprint.split(separator: ":")
        guard parts.count >= 8 else { return sha256Fingerprint }
        return "\(parts.prefix(4).joined(separator: ":"))…\(parts.suffix(4).joined(separator: ":"))"
    }
}

struct CertificateChallengeInfo: Identifiable, Equatable, Sendable {
    let id: UUID
    let host: String
    let port: Int
    let hostKey: String
    let commonName: String
    let sha256Fingerprint: String
    let previouslyTrustedFingerprint: String?

    init(
        id: UUID = UUID(),
        host: String,
        port: Int,
        commonName: String,
        sha256Fingerprint: String,
        previouslyTrustedFingerprint: String? = nil
    ) {
        self.id = id
        self.host = host
        self.port = port
        self.hostKey = Self.makeHostKey(host: host, port: port)
        self.commonName = commonName
        self.sha256Fingerprint = sha256Fingerprint
        self.previouslyTrustedFingerprint = previouslyTrustedFingerprint
    }

    var isFingerprintChanged: Bool {
        if let prev = previouslyTrustedFingerprint {
            return prev != sha256Fingerprint
        }
        return false
    }

    static func makeHostKey(host: String, port: Int) -> String {
        "\(host.lowercased()):\(port)"
    }
}
