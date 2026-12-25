import SwiftUI
import UIKit

@main
struct LinkAnythingApp: App {
    @StateObject private var hostStore = HostStore()
    @StateObject private var bonjour = BonjourDiscoveryService()
    @ObservedObject private var certStore = TrustedCertificateStore.shared

    @AppStorage("link_anything.device_name") private var deviceName: String = UIDevice.current.name
    @AppStorage("link_anything.keep_screen_awake") private var keepScreenAwake: Bool = true
    @AppStorage("link_anything.start_immersive") private var startImmersive: Bool = UIDevice.current.userInterfaceIdiom == .phone

    @State private var activeSession: HostEndpoint?

    var body: some Scene {
        WindowGroup {
            Group {
                if let session = activeSession {
                    RemoteSessionView(
                        endpoint: session,
                        deviceName: deviceName,
                        keepScreenAwake: keepScreenAwake,
                        startImmersive: startImmersive,
                        onExit: {
                            activeSession = nil
                        }
                    )
                    .transition(.opacity)
                } else {
                    HostHubView(
                        hostStore: hostStore,
                        bonjour: bonjour,
                        certStore: certStore,
                        deviceName: $deviceName,
                        keepScreenAwake: $keepScreenAwake,
                        startImmersive: $startImmersive,
                        onConnect: { endpoint in
                            activeSession = endpoint
                        }
                    )
                    .transition(.opacity)
                }
            }
            .animation(.easeInOut(duration: 0.2), value: activeSession?.id)
            .preferredColorScheme(.dark)
            .onOpenURL { incomingURL in
                if let parsed = HostInputParser.parse(incomingURL.absoluteString) {
                    let target = parsed.explicitScheme ? parsed.primaryURL : (parsed.fallbackURL ?? parsed.primaryURL)
                    let endpoint = HostEndpoint(
                        name: parsed.suggestedName,
                        urlString: target.absoluteString,
                        tls: target.scheme?.lowercased() == "https"
                    )
                    hostStore.recordConnection(endpoint)
                    activeSession = endpoint
                }
            }
        }
    }
}
