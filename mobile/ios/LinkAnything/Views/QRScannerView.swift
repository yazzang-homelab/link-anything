import AVFoundation
import SwiftUI
import UIKit

struct QRScannerView: View {
    let onScanned: (String) -> Void
    @Environment(\.dismiss) private var dismiss

    @State private var authorizationStatus: AVAuthorizationStatus = AVCaptureDevice.authorizationStatus(for: .video)
    @State private var cameraAvailable: Bool = AVCaptureDevice.default(for: .video) != nil
    @State private var torchOn = false
    @State private var scanError: String?

    var body: some View {
        NavigationStack {
            ZStack {
                AppTheme.background.ignoresSafeArea()

                if !cameraAvailable {
                    unavailableView(
                        icon: "camera.metering.unknown",
                        title: "Camera Unavailable",
                        message: "This device does not have an accessible camera. Enter your Link Anything host address manually on the previous screen.",
                        showSettingsButton: false
                    )
                } else {
                    switch authorizationStatus {
                    case .authorized:
                        scannerActiveView
                    case .notDetermined:
                        ProgressView("Requesting camera access…")
                            .tint(AppTheme.accentCyan)
                            .foregroundStyle(AppTheme.textPrimary)
                    case .denied, .restricted:
                        unavailableView(
                            icon: "camera.fill",
                            title: "Camera Access Required",
                            message: "Allow camera access in Settings to scan host QR codes from Link Anything.",
                            showSettingsButton: true
                        )
                    @unknown default:
                        unavailableView(
                            icon: "camera.fill",
                            title: "Camera Unavailable",
                            message: "Unable to access camera on this device.",
                            showSettingsButton: false
                        )
                    }
                }
            }
            .navigationTitle("Scan Host QR")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Close") { dismiss() }
                }
                if authorizationStatus == .authorized && cameraAvailable {
                    ToolbarItem(placement: .primaryAction) {
                        Button {
                            torchOn.toggle()
                        } label: {
                            Image(systemName: torchOn ? "flashlight.on.fill" : "flashlight.off.fill")
                        }
                        .accessibilityLabel(torchOn ? "Turn off flashlight" : "Turn on flashlight")
                    }
                }
            }
            .task {
                if authorizationStatus == .notDetermined {
                    let granted = await AVCaptureDevice.requestAccess(for: .video)
                    authorizationStatus = granted ? .authorized : .denied
                }
            }
        }
        .preferredColorScheme(.dark)
    }

    private var scannerActiveView: some View {
        ZStack {
            QRCameraPreview(
                torchOn: $torchOn,
                onCodeDetected: { payload in
                    let feedback = UINotificationFeedbackGenerator()
                    feedback.notificationOccurred(.success)
                    onScanned(payload)
                    dismiss()
                },
                onError: { message in
                    scanError = message
                }
            )
            .ignoresSafeArea()

            // Viewfinder reticle overlay
            VStack(spacing: 24) {
                Spacer()

                RoundedRectangle(cornerRadius: 22)
                    .stroke(AppTheme.brandGradient, lineWidth: 3)
                    .frame(width: 240, height: 240)
                    .background(Color.black.opacity(0.05), in: RoundedRectangle(cornerRadius: 22))
                    .shadow(color: AppTheme.accent.opacity(0.45), radius: 14)

                VStack(spacing: 6) {
                    Text("Point at your Link Anything host QR code")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(.white)
                    Text("Shown in the desktop app or host terminal banner")
                        .font(.caption)
                        .foregroundStyle(Color.white.opacity(0.75))
                }
                .padding(.horizontal, 18)
                .padding(.vertical, 10)
                .background(.ultraThinMaterial, in: Capsule())

                if let scanError {
                    Text(scanError)
                        .font(.caption)
                        .foregroundStyle(AppTheme.danger)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 8)
                        .background(AppTheme.panel.opacity(0.92), in: RoundedRectangle(cornerRadius: 10))
                }

                Spacer()
            }
            .padding()
        }
    }

    private func unavailableView(
        icon: String,
        title: String,
        message: String,
        showSettingsButton: Bool
    ) -> some View {
        VStack(spacing: 16) {
            Image(systemName: icon)
                .font(.system(size: 44))
                .foregroundStyle(AppTheme.accentCyan)
            Text(title)
                .font(.title3.weight(.semibold))
                .foregroundStyle(AppTheme.textPrimary)
            Text(message)
                .font(.subheadline)
                .foregroundStyle(AppTheme.textMuted)
                .multilineTextAlignment(.center)
                .frame(maxWidth: 320)

            if showSettingsButton {
                Button("Open Settings") {
                    if let url = URL(string: UIApplication.openSettingsURLString) {
                        UIApplication.shared.open(url)
                    }
                }
                .buttonStyle(.borderedProminent)
                .tint(AppTheme.accent)
            }
        }
        .padding(28)
    }
}

private struct QRCameraPreview: UIViewControllerRepresentable {
    @Binding var torchOn: Bool
    let onCodeDetected: (String) -> Void
    let onError: (String) -> Void

    func makeUIViewController(context: Context) -> QRCameraViewController {
        let vc = QRCameraViewController()
        vc.onCodeDetected = onCodeDetected
        vc.onError = onError
        return vc
    }

    func updateUIViewController(_ uiViewController: QRCameraViewController, context: Context) {
        uiViewController.setTorch(enabled: torchOn)
    }
}

private final class QRCameraViewController: UIViewController, AVCaptureMetadataOutputObjectsDelegate {
    var onCodeDetected: ((String) -> Void)?
    var onError: ((String) -> Void)?

    private let session = AVCaptureSession()
    private let sessionQueue = DispatchQueue(label: "com.linkanything.qr.session")
    private var previewLayer: AVCaptureVideoPreviewLayer?
    private var didEmitCode = false

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .black

        let preview = AVCaptureVideoPreviewLayer(session: session)
        preview.videoGravity = .resizeAspectFill
        preview.frame = view.bounds
        view.layer.addSublayer(preview)
        previewLayer = preview

        configureSession()
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        previewLayer?.frame = view.bounds
        updatePreviewOrientation()
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        didEmitCode = false
        sessionQueue.async { [weak self] in
            guard let self, !self.session.isRunning else { return }
            self.session.startRunning()
        }
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        setTorch(enabled: false)
        sessionQueue.async { [weak self] in
            guard let self, self.session.isRunning else { return }
            self.session.stopRunning()
        }
    }

    func setTorch(enabled: Bool) {
        sessionQueue.async {
            guard let device = AVCaptureDevice.default(for: .video),
                  device.hasTorch
            else { return }
            do {
                try device.lockForConfiguration()
                device.torchMode = enabled ? .on : .off
                device.unlockForConfiguration()
            } catch {
                // Ignore torch hardware errors
            }
        }
    }

    private func configureSession() {
        sessionQueue.async { [weak self] in
            guard let self else { return }
            self.session.beginConfiguration()
            defer { self.session.commitConfiguration() }

            guard let device = AVCaptureDevice.default(for: .video),
                  let input = try? AVCaptureDeviceInput(device: device),
                  self.session.canAddInput(input)
            else {
                DispatchQueue.main.async {
                    self.onError?("Could not initialize camera input.")
                }
                return
            }
            self.session.addInput(input)

            let output = AVCaptureMetadataOutput()
            guard self.session.canAddOutput(output) else {
                DispatchQueue.main.async {
                    self.onError?("Could not attach QR metadata output.")
                }
                return
            }
            self.session.addOutput(output)
            output.setMetadataObjectsDelegate(self, queue: .main)
            if output.availableMetadataObjectTypes.contains(.qr) {
                output.metadataObjectTypes = [.qr]
            }
        }
    }

    private func updatePreviewOrientation() {
        guard let connection = previewLayer?.connection else { return }
        let interfaceOrientation = view.window?.windowScene?.interfaceOrientation ?? .portrait
        if #available(iOS 17.0, *) {
            let angle: CGFloat
            switch interfaceOrientation {
            case .portrait: angle = 90
            case .landscapeRight: angle = 0
            case .landscapeLeft: angle = 180
            case .portraitUpsideDown: angle = 270
            default: angle = 90
            }
            if connection.isVideoRotationAngleSupported(angle) {
                connection.videoRotationAngle = angle
            }
        } else if connection.isVideoOrientationSupported {
            switch interfaceOrientation {
            case .portrait: connection.videoOrientation = .portrait
            case .landscapeRight: connection.videoOrientation = .landscapeRight
            case .landscapeLeft: connection.videoOrientation = .landscapeLeft
            case .portraitUpsideDown: connection.videoOrientation = .portraitUpsideDown
            default: connection.videoOrientation = .portrait
            }
        }
    }

    func metadataOutput(
        _ output: AVCaptureMetadataOutput,
        didOutput metadataObjects: [AVMetadataObject],
        from connection: AVCaptureConnection
    ) {
        guard !didEmitCode,
              let readable = metadataObjects.first as? AVMetadataMachineReadableCodeObject,
              readable.type == .qr,
              let value = readable.stringValue,
              !value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        else { return }

        didEmitCode = true
        sessionQueue.async { [weak self] in
            self?.session.stopRunning()
        }
        onCodeDetected?(value)
    }
}
