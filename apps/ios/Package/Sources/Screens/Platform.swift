import SwiftUI
import WebKit

// The few things that differ between iOS and the Mac. The Mac side is only
// there so the package builds without Xcode (Package.swift).

#if os(iOS)
    import UIKit

    extension View {
        func smallTitle() -> some View { navigationBarTitleDisplayMode(.inline) }
        func keyboardGoesAway() -> some View { scrollDismissesKeyboard(.interactively) }
        func addressField() -> some View {
            keyboardType(.URL).textContentType(.URL).textInputAutocapitalization(.never).autocorrectionDisabled().submitLabel(.go)
        }
    }

    extension Image {
        init?(data: Data) {
            guard let image = UIImage(data: data) else { return nil }
            self.init(uiImage: image)
        }
    }

    struct WebCanvas: UIViewRepresentable {
        let web: Web
        func makeUIView(context: Context) -> WKWebView { web.view }
        func updateUIView(_: WKWebView, context: Context) {}
    }

    @MainActor func copy(_ text: String) { UIPasteboard.general.string = text }
    @MainActor func openOutside(_ url: URL) { UIApplication.shared.open(url) }

    @MainActor func ask(_ question: String) async -> Bool {
        let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first { $0.activationState == .foregroundActive }
        guard var top = scene?.keyWindow?.rootViewController else { return false }
        while let next = top.presentedViewController { top = next }
        return await withCheckedContinuation { answer in
            let alert = UIAlertController(title: nil, message: question, preferredStyle: .alert)
            alert.addAction(UIAlertAction(title: "Cancel", style: .cancel) { _ in answer.resume(returning: false) })
            alert.addAction(UIAlertAction(title: "OK", style: .default) { _ in answer.resume(returning: true) })
            top.present(alert, animated: true)
        }
    }
#else
    import AppKit

    extension View {
        func smallTitle() -> some View { self }
        func keyboardGoesAway() -> some View { self }
        func addressField() -> some View { self }
    }

    extension Image {
        init?(data: Data) {
            guard let image = NSImage(data: data) else { return nil }
            self.init(nsImage: image)
        }
    }

    struct WebCanvas: NSViewRepresentable {
        let web: Web
        func makeNSView(context: Context) -> WKWebView { web.view }
        func updateNSView(_: WKWebView, context: Context) {}
    }

    @MainActor func copy(_ text: String) { NSPasteboard.general.setString(text, forType: .string) }
    @MainActor func openOutside(_ url: URL) { NSWorkspace.shared.open(url) }
    @MainActor func ask(_ question: String) async -> Bool { false }
#endif
