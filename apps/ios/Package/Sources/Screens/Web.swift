import Core
import SwiftUI
import WebKit

/// One of the web app's pages, signed in as the app is, without the web
/// app's own menus (apps/web/src/styles/inApp.css): the app has those.
struct WebScreen: View {
    let path: String
    @State private var web = Web(isWhole: false)

    var body: some View {
        WebPage(web: web, path: path)
            .navigationTitle(web.title)
            .smallTitle()
            .toolbar { ToolbarItem { WebMenu(web: web) } }
    }
}

/// The whole web app, menus and all: whatever the app has no screen for.
struct EverythingScreen: View {
    @State private var web = Web(isWhole: true)

    var body: some View { WebPage(web: web, path: "/w/-/home") }
}

private struct WebMenu: View {
    let web: Web

    var body: some View {
        Menu("More", systemImage: "ellipsis.circle") {
            Button("Reload", systemImage: "arrow.clockwise") { web.view.reload() }
            if let url = web.view.url { ShareLink(item: url) }
        }
    }
}

private struct WebPage: View {
    let web: Web
    let path: String
    @Environment(Session.self) private var session

    var body: some View {
        WebCanvas(web: web)
            .ignoresSafeArea(.container, edges: .bottom)
            .overlay {
                if let problem = web.problem {
                    ContentUnavailableView {
                        Label(problem, systemImage: "wifi.slash")
                    } actions: { Button("Try again") { web.open(path, as: session) } }
                    .background(.background)
                } else if web.isLoading { ProgressView() }
            }
            .onAppear { if web.view.url == nil { web.open(path, as: session) } }
            // The page's own sign-in: the session has ended, so ask the server.
            .onChange(of: web.isSignedOut) { _, out in if out { Task { await session.refresh() } } }
    }
}

@MainActor @Observable
final class Web: NSObject, WKNavigationDelegate, WKUIDelegate {
    private(set) var title = ""
    private(set) var isLoading = false
    private(set) var problem: String?
    private(set) var isSignedOut = false
    @ObservationIgnored private(set) lazy var view = make()
    @ObservationIgnored private var watching: [NSKeyValueObservation] = []
    @ObservationIgnored private var server: URL?
    private let isWhole: Bool

    init(isWhole: Bool) { self.isWhole = isWhole }

    func open(_ path: String, as session: Session) {
        guard let url = URL(string: path, relativeTo: session.account.server) else { return }
        server = session.account.server
        problem = nil
        isSignedOut = false
        isLoading = true
        Task {
            for cookie in session.account.cookies { await view.configuration.websiteDataStore.httpCookieStore.setCookie(cookie) }
            view.load(URLRequest(url: url))
        }
    }

    private func make() -> WKWebView {
        let configuration = WKWebViewConfiguration()
        if !isWhole {
            let mark = WKUserScript(source: "document.documentElement.dataset.inApp = ''", injectionTime: .atDocumentStart, forMainFrameOnly: true)
            configuration.userContentController.addUserScript(mark)
        }
        let view = WKWebView(frame: .zero, configuration: configuration)
        view.navigationDelegate = self
        view.uiDelegate = self
        view.allowsBackForwardNavigationGestures = isWhole
        watching = [
            view.observe(\.title) { [weak self] view, _ in
                MainActor.assumeIsolated { self?.title = view.title?.components(separatedBy: " · ").first ?? "" }
            },
            view.observe(\.url) { [weak self] view, _ in
                MainActor.assumeIsolated { self?.isSignedOut = view.url?.path() == "/sign-in" }
            },
        ]
        return view
    }

    /// Signing out takes what the pages kept on this device too.
    static func forget() {
        WKWebsiteDataStore.default().removeData(ofTypes: WKWebsiteDataStore.allWebsiteDataTypes(), modifiedSince: .distantPast) {}
    }

    // MARK: Where links lead

    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction) async -> WKNavigationActionPolicy {
        guard let url = action.request.url, action.targetFrame?.isMainFrame ?? true else { return .allow }
        if ["about", "blob", "data"].contains(url.scheme) || Place(url.absoluteString, on: server ?? url) != nil {
            if action.targetFrame == nil { webView.load(action.request) }
            return action.targetFrame == nil ? .cancel : .allow
        }
        openOutside(url)
        return .cancel
    }

    func webView(_ webView: WKWebView, didFinish _: WKNavigation!) { isLoading = false }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation _: WKNavigation!, withError error: Error) { failed(error) }

    func webView(_ webView: WKWebView, didFail _: WKNavigation!, withError error: Error) { failed(error) }

    /// iOS ends a page's process when memory is short: load it again.
    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) { webView.reload() }

    private func failed(_ error: Error) {
        isLoading = false
        if (error as? URLError)?.code == .cancelled || (error as NSError).code == NSURLErrorCancelled { return }
        problem = "Can’t open the page."
    }

    // MARK: The page's own questions

    func webView(_ webView: WKWebView, runJavaScriptConfirmPanelWithMessage message: String, initiatedByFrame _: WKFrameInfo) async -> Bool {
        await ask(message)
    }
}
