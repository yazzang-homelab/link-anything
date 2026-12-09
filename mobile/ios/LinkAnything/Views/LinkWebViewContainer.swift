import SwiftUI
import UIKit
import WebKit

/// Custom WKWebView subclass optimized for external hardware keyboards and full-screen remote control.
final class LinkWebView: WKWebView {
    override var canBecomeFirstResponder: Bool { true }

    /// Dispatches a synthetic key shortcut to the Link Anything web remote stage (`window` keydown/keyup).
    func sendShortcutKey(
        code: String,
        key: String,
        ctrl: Bool = false,
        alt: Bool = false,
        shift: Bool = false,
        meta: Bool = false
    ) {
        let escapedCode = code.replacingOccurrences(of: "'", with: "\\'")
        let escapedKey = key.replacingOccurrences(of: "'", with: "\\'")
        let js = """
        (function() {
          var init = {
            code: '\(escapedCode)',
            key: '\(escapedKey)',
            ctrlKey: \(ctrl ? "true" : "false"),
            altKey: \(alt ? "true" : "false"),
            shiftKey: \(shift ? "true" : "false"),
            metaKey: \(meta ? "true" : "false"),
            bubbles: true,
            cancelable: true
          };
          window.dispatchEvent(new KeyboardEvent('keydown', init));
          setTimeout(function() {
            window.dispatchEvent(new KeyboardEvent('keyup', init));
          }, 35);
        })();
        """
        evaluateJavaScript(js, completionHandler: nil)
    }
}

@MainActor
final class WebSessionController: ObservableObject {
    @Published var isLoading = true
    @Published var pageTitle: String?
    @Published var loadError: String?
    @Published var isSecureConnection = false
    @Published var pendingTLSChallenge: CertificateChallengeInfo?
    @Published var downloadedFileURL: URL?

    fileprivate weak var webView: LinkWebView?
    fileprivate var pendingChallengeHandlers: [String: [(SecTrust, (URLSession.AuthChallengeDisposition, URLCredential?) -> Void)]] = [:]

    func reload() {
        loadError = nil
        isLoading = true
        if let webView {
            if webView.url != nil {
                webView.reload()
            }
        }
    }

    func focusForKeyboard() {
        webView?.becomeFirstResponder()
    }

    func sendShortcut(
        code: String,
        key: String,
        ctrl: Bool = false,
        alt: Bool = false,
        shift: Bool = false,
        meta: Bool = false
    ) {
        webView?.sendShortcutKey(code: code, key: key, ctrl: ctrl, alt: alt, shift: shift, meta: meta)
    }

    func resolvePendingTLSChallenge(trust: Bool) {
        guard let challenge = pendingTLSChallenge else { return }
        let key = "\(challenge.hostKey)|\(challenge.sha256Fingerprint)"
        let handlers = pendingChallengeHandlers.removeValue(forKey: key) ?? []
        pendingTLSChallenge = nil

        if trust {
            TrustedCertificateStore.shared.trust(challenge)
            for (serverTrust, handler) in handlers {
                handler(.useCredential, URLCredential(trust: serverTrust))
            }
        } else {
            for (_, handler) in handlers {
                handler(.cancelAuthenticationChallenge, nil)
            }
        }

        // Advance to any remaining queued challenges for other hosts
        if let nextKey = pendingChallengeHandlers.keys.first,
           let nextChallenge = queuedChallengeMeta[nextKey] {
            pendingTLSChallenge = nextChallenge
        }
        queuedChallengeMeta.removeValue(forKey: key)
    }

    func cancelAllPendingChallenges() {
        let all = pendingChallengeHandlers
        pendingChallengeHandlers.removeAll()
        queuedChallengeMeta.removeAll()
        pendingTLSChallenge = nil
        for entries in all.values {
            for (_, handler) in entries {
                handler(.cancelAuthenticationChallenge, nil)
            }
        }
    }

    fileprivate var queuedChallengeMeta: [String: CertificateChallengeInfo] = [:]

    fileprivate func enqueueTLSChallenge(
        _ info: CertificateChallengeInfo,
        serverTrust: SecTrust,
        completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
    ) {
        let key = "\(info.hostKey)|\(info.sha256Fingerprint)"
        pendingChallengeHandlers[key, default: []].append((serverTrust, completionHandler))
        queuedChallengeMeta[key] = info
        if pendingTLSChallenge == nil {
            pendingTLSChallenge = info
        }
    }
}

struct LinkWebViewContainer: UIViewRepresentable {
    let url: URL
    let deviceName: String
    @ObservedObject var controller: WebSessionController

    func makeCoordinator() -> Coordinator {
        Coordinator(controller: controller)
    }

    func makeUIView(context: Context) -> LinkWebView {
        let config = WKWebViewConfiguration()
        config.allowsInlineMediaPlayback = true
        config.mediaTypesRequiringUserActionForPlayback = []
        config.allowsPictureInPictureMediaPlayback = true
        config.allowsAirPlayForMediaPlayback = true
        config.defaultWebpagePreferences.allowsContentJavaScript = true
        config.preferences.isElementFullscreenEnabled = true

        // Pre-seed Link Anything's saved device name if unset so pairing shows the real iPhone/iPad name
        let escapedName = deviceName
            .replacingOccurrences(of: "\\", with: "\\\\")
            .replacingOccurrences(of: "'", with: "\\'")
            .replacingOccurrences(of: "\n", with: " ")
        let initScriptSource = """
        (function() {
          try {
            if (!localStorage.getItem('link_device_name')) {
              localStorage.setItem('link_device_name', '\(escapedName)');
            }
          } catch (e) {}
        })();
        """
        let initScript = WKUserScript(source: initScriptSource, injectionTime: .atDocumentStart, forMainFrameOnly: true)
        config.userContentController.addUserScript(initScript)

        let webView = LinkWebView(frame: .zero, configuration: config)
        webView.navigationDelegate = context.coordinator
        webView.uiDelegate = context.coordinator
        webView.isOpaque = false
        webView.backgroundColor = UIColor(AppTheme.background)
        webView.scrollView.backgroundColor = UIColor(AppTheme.background)
        webView.scrollView.contentInsetAdjustmentBehavior = .never
        webView.scrollView.bounces = false
        webView.allowsBackForwardNavigationGestures = false

        controller.webView = webView
        context.coordinator.loadedURL = url
        webView.load(URLRequest(url: url))
        return webView
    }

    func updateUIView(_ webView: LinkWebView, context: Context) {
        if context.coordinator.loadedURL != url {
            context.coordinator.loadedURL = url
            controller.loadError = nil
            controller.isLoading = true
            webView.load(URLRequest(url: url))
        }
    }

    static func dismantleUIView(_ webView: LinkWebView, coordinator: Coordinator) {
        webView.stopLoading()
        webView.navigationDelegate = nil
        webView.uiDelegate = nil
        coordinator.controller.cancelAllPendingChallenges()
    }

    @MainActor
    final class Coordinator: NSObject, WKNavigationDelegate, WKUIDelegate, WKDownloadDelegate {
        let controller: WebSessionController
        var loadedURL: URL?
        private var downloadDestinations: [ObjectIdentifier: URL] = [:]

        init(controller: WebSessionController) {
            self.controller = controller
        }

        // MARK: - WKNavigationDelegate

        func webView(_ webView: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) {
            controller.isLoading = true
            controller.loadError = nil
        }

        func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
            controller.isLoading = false
            controller.loadError = nil
            controller.pageTitle = webView.title
            controller.isSecureConnection = webView.url?.scheme?.lowercased() == "https"
            webView.becomeFirstResponder()
        }

        func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
            handleLoadFailure(error)
        }

        func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
            handleLoadFailure(error)
        }

        private func handleLoadFailure(_ error: Error) {
            let nsError = error as NSError
            // Ignore cancelled navigations (e.g., rapid reload or download handoff)
            if nsError.domain == NSURLErrorDomain && nsError.code == NSURLErrorCancelled {
                return
            }
            if nsError.domain == "WebKitErrorDomain" && nsError.code == 102 {
                // Frame load interrupted by policy change (normal for file downloads)
                return
            }
            controller.isLoading = false
            controller.loadError = error.localizedDescription
        }

        func webView(
            _ webView: WKWebView,
            decidePolicyFor navigationAction: WKNavigationAction,
            preferences: WKWebpagePreferences,
            decisionHandler: @escaping (WKNavigationActionPolicy, WKWebpagePreferences) -> Void
        ) {
            preferences.allowsContentJavaScript = true
            if navigationAction.shouldPerformDownload {
                decisionHandler(.download, preferences)
                return
            }
            decisionHandler(.allow, preferences)
        }

        func webView(
            _ webView: WKWebView,
            decidePolicyFor navigationResponse: WKNavigationResponse,
            decisionHandler: @escaping (WKNavigationResponsePolicy) -> Void
        ) {
            if let http = navigationResponse.response as? HTTPURLResponse,
               let disposition = http.value(forHTTPHeaderField: "Content-Disposition")?.lowercased(),
               disposition.contains("attachment") {
                decisionHandler(.download)
                return
            }
            if !navigationResponse.canShowMIMEType {
                decisionHandler(.download)
                return
            }
            decisionHandler(.allow)
        }

        func webView(_ webView: WKWebView, navigationAction: WKNavigationAction, didBecome download: WKDownload) {
            download.delegate = self
        }

        func webView(_ webView: WKWebView, navigationResponse: WKNavigationResponse, didBecome download: WKDownload) {
            download.delegate = self
        }

        func webView(
            _ webView: WKWebView,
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
            switch TrustedCertificateStore.shared.evaluate(serverTrust: serverTrust, host: host, port: port) {
            case .systemTrusted:
                completionHandler(.performDefaultHandling, nil)
            case .userTrusted:
                completionHandler(.useCredential, URLCredential(trust: serverTrust))
            case .requiresApproval(let info):
                controller.enqueueTLSChallenge(info, serverTrust: serverTrust, completionHandler: completionHandler)
            case .invalid:
                completionHandler(.cancelAuthenticationChallenge, nil)
            }
        }

        // MARK: - WKDownloadDelegate

        func download(
            _ download: WKDownload,
            decideDestinationUsing response: URLResponse,
            suggestedFilename: String,
            completionHandler: @escaping (URL?) -> Void
        ) {
            let safeName = suggestedFilename.isEmpty ? "download.bin" : suggestedFilename
            let dir = FileManager.default.temporaryDirectory
                .appendingPathComponent("LinkAnythingDownloads", isDirectory: true)
                .appendingPathComponent(UUID().uuidString, isDirectory: true)
            do {
                try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
                let destination = dir.appendingPathComponent(safeName)
                downloadDestinations[ObjectIdentifier(download)] = destination
                completionHandler(destination)
            } catch {
                completionHandler(nil)
            }
        }

        func downloadDidFinish(_ download: WKDownload) {
            if let fileURL = downloadDestinations.removeValue(forKey: ObjectIdentifier(download)) {
                controller.downloadedFileURL = fileURL
            }
        }

        func download(_ download: WKDownload, didFailWithError error: Error, resumeData: Data?) {
            downloadDestinations.removeValue(forKey: ObjectIdentifier(download))
        }

        // MARK: - WKUIDelegate

        func webView(
            _ webView: WKWebView,
            createWebViewWith configuration: WKWebViewConfiguration,
            for navigationAction: WKNavigationAction,
            windowFeatures: WKWindowFeatures
        ) -> WKWebView? {
            if let targetURL = navigationAction.request.url {
                if targetURL.host == loadedURL?.host {
                    webView.load(navigationAction.request)
                } else {
                    UIApplication.shared.open(targetURL)
                }
            }
            return nil
        }

        func webView(
            _ webView: WKWebView,
            requestMediaCapturePermissionFor origin: WKSecurityOrigin,
            initiatedByFrame frame: WKFrameInfo,
            type: WKMediaCaptureType,
            decisionHandler: @escaping (WKPermissionDecision) -> Void
        ) {
            decisionHandler(.prompt)
        }

        func webView(
            _ webView: WKWebView,
            runJavaScriptAlertPanelWithMessage message: String,
            initiatedByFrame frame: WKFrameInfo,
            completionHandler: @escaping () -> Void
        ) {
            guard let presenter = topMostViewController() else {
                completionHandler()
                return
            }
            let alert = UIAlertController(title: "Link Anything", message: message, preferredStyle: .alert)
            alert.addAction(UIAlertAction(title: "OK", style: .default) { _ in completionHandler() })
            presenter.present(alert, animated: true)
        }

        func webView(
            _ webView: WKWebView,
            runJavaScriptConfirmPanelWithMessage message: String,
            initiatedByFrame frame: WKFrameInfo,
            completionHandler: @escaping (Bool) -> Void
        ) {
            guard let presenter = topMostViewController() else {
                completionHandler(false)
                return
            }
            let alert = UIAlertController(title: "Link Anything", message: message, preferredStyle: .alert)
            alert.addAction(UIAlertAction(title: "Cancel", style: .cancel) { _ in completionHandler(false) })
            alert.addAction(UIAlertAction(title: "OK", style: .default) { _ in completionHandler(true) })
            presenter.present(alert, animated: true)
        }

        func webView(
            _ webView: WKWebView,
            runJavaScriptTextInputPanelWithPrompt prompt: String,
            defaultText: String?,
            initiatedByFrame frame: WKFrameInfo,
            completionHandler: @escaping (String?) -> Void
        ) {
            guard let presenter = topMostViewController() else {
                completionHandler(nil)
                return
            }
            let alert = UIAlertController(title: "Link Anything", message: prompt, preferredStyle: .alert)
            alert.addTextField { tf in
                tf.text = defaultText
            }
            alert.addAction(UIAlertAction(title: "Cancel", style: .cancel) { _ in completionHandler(nil) })
            alert.addAction(UIAlertAction(title: "OK", style: .default) { _ in
                completionHandler(alert.textFields?.first?.text)
            })
            presenter.present(alert, animated: true)
        }

        private func topMostViewController() -> UIViewController? {
            let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
            let keyWindow = scenes.flatMap(\.windows).first(where: \.isKeyWindow)
            var top = keyWindow?.rootViewController
            while let presented = top?.presentedViewController {
                top = presented
            }
            return top
        }
    }
}
