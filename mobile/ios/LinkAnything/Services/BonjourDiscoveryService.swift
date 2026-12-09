import Darwin
import Foundation
import Network

/// Discovers Link Anything hosts advertising `_link-anything._tcp` on the local network via `NWBrowser`.
@MainActor
final class BonjourDiscoveryService: ObservableObject {
    static let serviceType = "_link-anything._tcp"

    enum Status: Equatable {
        case idle
        case browsing
        case permissionDenied
        case failed(String)
    }

    @Published private(set) var discoveredHosts: [HostEndpoint] = []
    @Published private(set) var status: Status = .idle

    private var browser: NWBrowser?
    private let queue = DispatchQueue(label: "com.linkanything.bonjour", qos: .utility)
    private var resolvedByServiceKey: [String: HostEndpoint] = [:]
    private var activeProbes: [String: NWConnection] = [:]

    private static let dnsPolicyDeniedError: Int32 = -65570

    func start() {
        stop()

        let params = NWParameters()
        params.includePeerToPeer = false
        let descriptor = NWBrowser.Descriptor.bonjourWithTXTRecord(type: Self.serviceType, domain: nil)
        let browser = NWBrowser(for: descriptor, using: params)

        browser.stateUpdateHandler = { [weak self] state in
            Task { @MainActor [weak self] in
                guard let self else { return }
                switch state {
                case .ready:
                    self.status = .browsing
                case .waiting(let error):
                    if case .dns(let dnsErr) = error, dnsErr == Self.dnsPolicyDeniedError {
                        self.status = .permissionDenied
                    } else {
                        self.status = .browsing
                    }
                case .failed(let error):
                    if case .dns(let dnsErr) = error, dnsErr == Self.dnsPolicyDeniedError {
                        self.status = .permissionDenied
                    } else {
                        self.status = .failed(error.localizedDescription)
                    }
                case .cancelled:
                    self.status = .idle
                default:
                    break
                }
            }
        }

        browser.browseResultsChangedHandler = { [weak self] results, _ in
            Task { @MainActor [weak self] in
                self?.handleBrowseResults(results)
            }
        }

        self.browser = browser
        status = .browsing
        browser.start(queue: queue)
    }

    func refresh() {
        resolvedByServiceKey.removeAll()
        discoveredHosts.removeAll()
        start()
    }

    func stop() {
        browser?.cancel()
        browser = nil
        for conn in activeProbes.values {
            conn.cancel()
        }
        activeProbes.removeAll()
        status = .idle
    }

    private func handleBrowseResults(_ results: Set<NWBrowser.Result>) {
        var currentKeys = Set<String>()

        for result in results {
            guard case let .service(name, type, domain, _) = result.endpoint else { continue }
            let serviceKey = "\(name).\(type)\(domain)"
            currentKeys.insert(serviceKey)

            let txt = Self.parseTXTRecord(from: result.metadata)
            if resolvedByServiceKey[serviceKey] != nil {
                // Keep existing resolved IP/port while updating TXT metadata if needed
                continue
            }

            resolveEndpoint(result.endpoint, serviceKey: serviceKey, fallbackName: name, txt: txt)
        }

        // Prune vanished services
        let staleKeys = Set(resolvedByServiceKey.keys).subtracting(currentKeys)
        for key in staleKeys {
            resolvedByServiceKey.removeValue(forKey: key)
            activeProbes[key]?.cancel()
            activeProbes.removeValue(forKey: key)
        }
        publishSortedHosts()
    }

    private func resolveEndpoint(
        _ endpoint: NWEndpoint,
        serviceKey: String,
        fallbackName: String,
        txt: ParsedBonjourTXT
    ) {
        activeProbes[serviceKey]?.cancel()

        let params = NWParameters.tcp
        let conn = NWConnection(to: endpoint, using: params)
        activeProbes[serviceKey] = conn

        conn.stateUpdateHandler = { [weak self, weak conn] state in
            switch state {
            case .ready:
                let remoteEndpoint = conn?.currentPath?.remoteEndpoint
                conn?.cancel()
                guard let self,
                      case let .hostPort(host, port) = remoteEndpoint,
                      let hostString = Self.formatHost(host)
                else { return }
                let portNumber = Int(port.rawValue)
                Task { @MainActor in
                    self.activeProbes.removeValue(forKey: serviceKey)
                    self.recordResolved(
                        serviceKey: serviceKey,
                        address: hostString,
                        port: portNumber,
                        fallbackName: fallbackName,
                        txt: txt
                    )
                }
            case .failed, .cancelled:
                Task { @MainActor [weak self] in
                    self?.activeProbes.removeValue(forKey: serviceKey)
                }
            default:
                break
            }
        }

        conn.start(queue: queue)

        // Cancel stale resolution probe after 4 seconds
        queue.asyncAfter(deadline: .now() + 4.0) { [weak conn] in
            guard let conn else { return }
            if case .cancelled = conn.state {
                return
            }
            conn.cancel()
        }
    }

    private func recordResolved(
        serviceKey: String,
        address: String,
        port: Int,
        fallbackName: String,
        txt: ParsedBonjourTXT
    ) {
        let scheme = txt.tls ? "https" : "http"
        let formattedHost = address.contains(":") && !address.hasPrefix("[") ? "[\(address)]" : address
        let urlString = "\(scheme)://\(formattedHost):\(port)"

        let endpoint = HostEndpoint(
            id: txt.hostId ?? serviceKey,
            name: txt.name ?? fallbackName,
            urlString: urlString,
            os: txt.os,
            version: txt.version,
            tls: txt.tls,
            hostId: txt.hostId
        )
        resolvedByServiceKey[serviceKey] = endpoint
        publishSortedHosts()
    }

    private func publishSortedHosts() {
        var dedupedByHostId: [String: HostEndpoint] = [:]
        for item in resolvedByServiceKey.values {
            let key = item.hostId ?? item.originKey
            dedupedByHostId[key] = item
        }
        discoveredHosts = dedupedByHostId.values.sorted {
            $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending
        }
    }

    struct ParsedBonjourTXT: Equatable, Sendable {
        let hostId: String?
        let name: String?
        let os: HostOS
        let tls: Bool
        let version: String?
    }

    nonisolated static func parseTXTDictionary(_ dict: [String: String]) -> ParsedBonjourTXT {
        ParsedBonjourTXT(
            hostId: dict["host_id"].flatMap { $0.isEmpty ? nil : $0 },
            name: dict["name"].flatMap { $0.isEmpty ? nil : $0 },
            os: HostOS(rawInsensitive: dict["os"]),
            tls: dict["tls"] == "1" || dict["tls"]?.lowercased() == "true",
            version: dict["version"].flatMap { $0.isEmpty ? nil : $0 }
        )
    }

    nonisolated static func parseTXTRecord(from metadata: NWBrowser.Result.Metadata) -> ParsedBonjourTXT {
        guard case let .bonjour(record) = metadata else {
            return ParsedBonjourTXT(hostId: nil, name: nil, os: .other, tls: false, version: nil)
        }
        return parseTXTDictionary(record.dictionary)
    }

    nonisolated static func formatHost(_ host: NWEndpoint.Host) -> String? {
        switch host {
        case .ipv4(let ipv4):
            let bytes = [UInt8](ipv4.rawValue)
            guard bytes.count == 4 else { return nil }
            let ip = "\(bytes[0]).\(bytes[1]).\(bytes[2]).\(bytes[3])"
            return ip == "127.0.0.1" ? nil : ip
        case .ipv6(let ipv6):
            let bytes = [UInt8](ipv6.rawValue)
            guard bytes.count == 16 else { return nil }
            var addr = in6_addr()
            withUnsafeMutableBytes(of: &addr) { dst in
                bytes.withUnsafeBytes { src in
                    dst.copyMemory(from: src)
                }
            }
            var buffer = [CChar](repeating: 0, count: Int(INET6_ADDRSTRLEN))
            guard inet_ntop(AF_INET6, &addr, &buffer, socklen_t(INET6_ADDRSTRLEN)) != nil else {
                return nil
            }
            let ip = String(cString: buffer)
            if ip == "::1" || ip.lowercased().hasPrefix("fe80:") {
                return nil
            }
            return ip
        case .name(let name, _):
            let cleaned = name.hasSuffix(".") ? String(name.dropLast()) : name
            return cleaned.isEmpty ? nil : cleaned
        @unknown default:
            return nil
        }
    }
}
