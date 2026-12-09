import CryptoKit
import Foundation
import Security

/// Thread-safe store for user-approved self-signed TLS certificates (pinned by host:port + SHA-256).
final class TrustedCertificateStore: ObservableObject, @unchecked Sendable {
    static let shared = TrustedCertificateStore()

    @Published private(set) var certificates: [TrustedCertificate] = []

    private let lock = NSLock()
    private var map: [String: TrustedCertificate] = [:]
    private let defaults: UserDefaults
    private let storageKey = "link_anything.trusted_tls_certs.v1"

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        loadInitial()
    }

    func isTrusted(hostKey: String, sha256Fingerprint: String) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return map[hostKey.lowercased()]?.sha256Fingerprint == sha256Fingerprint
    }

    func previouslyTrustedFingerprint(for hostKey: String) -> String? {
        lock.lock()
        defer { lock.unlock() }
        return map[hostKey.lowercased()]?.sha256Fingerprint
    }

    func trust(_ info: CertificateChallengeInfo) {
        let cert = TrustedCertificate(
            hostKey: info.hostKey,
            host: info.host,
            port: info.port,
            commonName: info.commonName,
            sha256Fingerprint: info.sha256Fingerprint,
            trustedAt: Date()
        )
        lock.lock()
        map[cert.hostKey] = cert
        let snapshot = sortedSnapshotLocked()
        persistLocked(snapshot)
        lock.unlock()

        DispatchQueue.main.async {
            self.certificates = snapshot
        }
    }

    func revoke(hostKey: String) {
        lock.lock()
        map.removeValue(forKey: hostKey.lowercased())
        let snapshot = sortedSnapshotLocked()
        persistLocked(snapshot)
        lock.unlock()

        DispatchQueue.main.async {
            self.certificates = snapshot
        }
    }

    func revokeAll() {
        lock.lock()
        map.removeAll()
        persistLocked([])
        lock.unlock()

        DispatchQueue.main.async {
            self.certificates = []
        }
    }

    /// Evaluates a server trust challenge.
    /// Returns:
    /// - `.systemTrusted` when validated by system root CAs
    /// - `.userTrusted` when matching a previously user-approved SHA-256 fingerprint for `host:port`
    /// - `.requiresApproval(CertificateChallengeInfo)` when untrusted / self-signed / changed
    /// - `.invalid` when certificate chain is unavailable
    enum TrustEvaluation: Sendable {
        case systemTrusted
        case userTrusted
        case requiresApproval(CertificateChallengeInfo)
        case invalid
    }

    func evaluate(serverTrust: SecTrust, host: String, port: Int) -> TrustEvaluation {
        var cfError: CFError?
        if SecTrustEvaluateWithError(serverTrust, &cfError) {
            return .systemTrusted
        }

        guard let chain = SecTrustCopyCertificateChain(serverTrust) as? [SecCertificate],
              let leaf = chain.first
        else {
            return .invalid
        }

        let derData = SecCertificateCopyData(leaf) as Data
        let fingerprint = Self.sha256Fingerprint(of: derData)
        let commonName = (SecCertificateCopySubjectSummary(leaf) as String?) ?? host
        let hostKey = CertificateChallengeInfo.makeHostKey(host: host, port: port)

        if isTrusted(hostKey: hostKey, sha256Fingerprint: fingerprint) {
            return .userTrusted
        }

        let previous = previouslyTrustedFingerprint(for: hostKey)
        let info = CertificateChallengeInfo(
            host: host,
            port: port,
            commonName: commonName,
            sha256Fingerprint: fingerprint,
            previouslyTrustedFingerprint: previous
        )
        return .requiresApproval(info)
    }

    static func sha256Fingerprint(of derData: Data) -> String {
        let digest = SHA256.hash(data: derData)
        return digest.map { String(format: "%02X", $0) }.joined(separator: ":")
    }

    private func loadInitial() {
        guard let data = defaults.data(forKey: storageKey),
              let decoded = try? JSONDecoder().decode([TrustedCertificate].self, from: data)
        else {
            return
        }
        lock.lock()
        for item in decoded {
            map[item.hostKey] = item
        }
        let snapshot = sortedSnapshotLocked()
        lock.unlock()
        certificates = snapshot
    }

    private func sortedSnapshotLocked() -> [TrustedCertificate] {
        map.values.sorted { $0.trustedAt > $1.trustedAt }
    }

    private func persistLocked(_ list: [TrustedCertificate]) {
        guard let data = try? JSONEncoder().encode(list) else { return }
        defaults.set(data, forKey: storageKey)
    }
}
