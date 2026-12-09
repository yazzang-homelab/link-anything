import Foundation

struct HostHealthResponse: Decodable, Sendable {
    let status: String
    let version: String?
    let os: String?
}

enum HostProbeResult: Sendable {
    case reachable(url: URL, health: HostHealthResponse)
    case tlsApprovalRequired(url: URL, challenge: CertificateChallengeInfo)
    case unreachable(reason: String)
}

/// Probes `/api/health` on a target host before launching the workspace.
/// When the user omits a scheme (`host:8484`), tries HTTPS first and seamlessly falls back to HTTP.
final class HostHealthProber: Sendable {
    private let certStore: TrustedCertificateStore

    init(certStore: TrustedCertificateStore = .shared) {
        self.certStore = certStore
    }

    func probe(_ normalized: NormalizedHostInput) async -> HostProbeResult {
        let first = await probeSingleURL(normalized.primaryURL)
        switch first {
        case .reachable, .tlsApprovalRequired:
            return first
        case .unreachable(let primaryErr):
            guard !normalized.explicitScheme, let fallback = normalized.fallbackURL else {
                return .unreachable(reason: primaryErr)
            }
            return await probeSingleURL(fallback)
        }
    }

    func probeSingleURL(_ baseURL: URL) async -> HostProbeResult {
        guard var comps = URLComponents(url: baseURL, resolvingAgainstBaseURL: false) else {
            return .unreachable(reason: "Invalid URL")
        }
        comps.path = "/api/health"
        comps.query = nil
        comps.fragment = nil
        guard let healthURL = comps.url else {
            return .unreachable(reason: "Invalid health endpoint URL")
        }

        let delegate = ProbeSessionDelegate(certStore: certStore)
        let config = URLSessionConfiguration.ephemeral
        config.timeoutIntervalForRequest = 3.5
        config.timeoutIntervalForResource = 4.5
        config.waitsForConnectivity = false

        let session = URLSession(configuration: config, delegate: delegate, delegateQueue: nil)
        defer { session.finishTasksAndInvalidate() }

        var request = URLRequest(url: healthURL)
        request.httpMethod = "GET"
        request.cachePolicy = .reloadIgnoringLocalAndRemoteCacheData

        do {
            let (data, response) = try await session.data(for: request)
            if let http = response as? HTTPURLResponse, !(200..<300).contains(http.statusCode) {
                return .unreachable(reason: "Host responded with HTTP \(http.statusCode)")
            }
            if let decoded = try? JSONDecoder().decode(HostHealthResponse.self, from: data) {
                return .reachable(url: baseURL, health: decoded)
            }
            return .reachable(
                url: baseURL,
                health: HostHealthResponse(status: "ok", version: nil, os: nil)
            )
        } catch {
            if let challenge = delegate.capturedChallenge {
                return .tlsApprovalRequired(url: baseURL, challenge: challenge)
            }
            return .unreachable(reason: error.localizedDescription)
        }
    }
}

private final class ProbeSessionDelegate: NSObject, URLSessionDelegate, @unchecked Sendable {
    private let certStore: TrustedCertificateStore
    private let lock = NSLock()
    private var _capturedChallenge: CertificateChallengeInfo?

    var capturedChallenge: CertificateChallengeInfo? {
        lock.lock()
        defer { lock.unlock() }
        return _capturedChallenge
    }

    init(certStore: TrustedCertificateStore) {
        self.certStore = certStore
    }

    func urlSession(
        _ session: URLSession,
        didReceive challenge: URLAuthenticationChallenge,
        completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
    ) {
        guard challenge.protectionSpace.authenticationMethod == NSURLAuthenticationMethodServerTrust,
              let serverTrust = challenge.protectionSpace.serverTrust
        else {
            completionHandler(.performDefaultHandling, nil)
            return
        }

        let host = challenge.protectionSpace.host
        let port = challenge.protectionSpace.port
        switch certStore.evaluate(serverTrust: serverTrust, host: host, port: port) {
        case .systemTrusted:
            completionHandler(.performDefaultHandling, nil)
        case .userTrusted:
            completionHandler(.useCredential, URLCredential(trust: serverTrust))
        case .requiresApproval(let info):
            lock.lock()
            _capturedChallenge = info
            lock.unlock()
            completionHandler(.cancelAuthenticationChallenge, nil)
        case .invalid:
            completionHandler(.cancelAuthenticationChallenge, nil)
        }
    }
}
