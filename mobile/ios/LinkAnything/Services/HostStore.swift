import Foundation

@MainActor
final class HostStore: ObservableObject {
    @Published private(set) var savedHosts: [HostEndpoint] = []

    private let defaults: UserDefaults
    private let storageKey = "link_anything.saved_hosts.v1"

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        load()
    }

    var pinnedHosts: [HostEndpoint] {
        savedHosts.filter(\.pinned).sorted(by: sortByRecency)
    }

    var recentHosts: [HostEndpoint] {
        savedHosts.filter { !$0.pinned }.sorted(by: sortByRecency)
    }

    func recordConnection(_ endpoint: HostEndpoint) {
        var updated = endpoint
        updated.lastConnectedAt = Date()

        if let idx = matchingIndex(for: updated) {
            let existing = savedHosts[idx]
            updated.id = existing.id
            updated.pinned = existing.pinned
            if updated.name.isEmpty {
                updated.name = existing.name
            }
            if updated.os == .other {
                updated.os = existing.os
            }
            if updated.version == nil {
                updated.version = existing.version
            }
            if updated.hostId == nil {
                updated.hostId = existing.hostId
            }
            savedHosts[idx] = updated
        } else {
            savedHosts.insert(updated, at: 0)
        }

        // Keep recent list tidy while preserving all pinned hosts
        let pinned = savedHosts.filter(\.pinned)
        let unpinned = savedHosts.filter { !$0.pinned }.sorted(by: sortByRecency).prefix(20)
        savedHosts = pinned + unpinned
        persist()
    }

    func togglePin(_ host: HostEndpoint) {
        guard let idx = savedHosts.firstIndex(where: { $0.id == host.id }) else { return }
        savedHosts[idx].pinned.toggle()
        persist()
    }

    func rename(_ host: HostEndpoint, to newName: String) {
        let trimmed = newName.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty,
              let idx = savedHosts.firstIndex(where: { $0.id == host.id })
        else { return }
        savedHosts[idx].name = trimmed
        persist()
    }

    func remove(_ host: HostEndpoint) {
        savedHosts.removeAll { $0.id == host.id }
        persist()
    }

    func removeAllUnpinned() {
        savedHosts.removeAll { !$0.pinned }
        persist()
    }

    private func matchingIndex(for candidate: HostEndpoint) -> Int? {
        if let hostId = candidate.hostId, !hostId.isEmpty,
           let idx = savedHosts.firstIndex(where: { $0.hostId == hostId && $0.originKey == candidate.originKey }) {
            return idx
        }
        return savedHosts.firstIndex(where: { $0.originKey == candidate.originKey })
    }

    private func sortByRecency(_ lhs: HostEndpoint, _ rhs: HostEndpoint) -> Bool {
        let lDate = lhs.lastConnectedAt ?? .distantPast
        let rDate = rhs.lastConnectedAt ?? .distantPast
        if lDate != rDate {
            return lDate > rDate
        }
        return lhs.name.localizedCaseInsensitiveCompare(rhs.name) == .orderedAscending
    }

    private func load() {
        guard let data = defaults.data(forKey: storageKey),
              let decoded = try? JSONDecoder().decode([HostEndpoint].self, from: data)
        else {
            savedHosts = []
            return
        }
        savedHosts = decoded
    }

    private func persist() {
        guard let data = try? JSONEncoder().encode(savedHosts) else { return }
        defaults.set(data, forKey: storageKey)
    }
}
