import AuthenticationServices
import Core
import SwiftUI

struct SignInScreen: View {
    let finished: (Account) throws -> Void
    @AppStorage("server") private var address = ""
    @State private var problem: String?
    @State private var isBusy = false
    @Environment(\.webAuthenticationSession) private var browser

    var body: some View {
        Form {
            Section {
                VStack(spacing: 8) {
                    Image(systemName: "bubble.left.and.text.bubble.right")
                        .font(.largeTitle)
                        .foregroundStyle(.tint)
                        .accessibilityHidden(true)
                    Text("Agent Workspace").font(.title.bold())
                    Text("Sign in to your own server.").foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity)
                .padding(.vertical)
            }
            .listRowBackground(Color.clear)
            Section {
                TextField("work.example.com", text: $address)
                    .addressField()
                    .onSubmit(signIn)
                    .accessibilityLabel("Server address")
                    .accessibilityIdentifier("server")
            } header: {
                Text("Server address")
            } footer: {
                if let problem { Text(problem).foregroundStyle(.red) } else {
                    Text("The address you open in a browser. You sign in there, and come back here.")
                }
            }
            Button(action: signIn) {
                if isBusy { ProgressView().frame(maxWidth: .infinity) } else { Text("Sign in").frame(maxWidth: .infinity) }
            }
            .disabled(isBusy || address.isEmpty)
            .accessibilityIdentifier("sign-in")
        }
        .formStyle(.grouped)
    }

    private func signIn() {
        guard let server = SignIn.server(from: address) else {
            problem = "That doesn’t look like a server’s address. It starts with https."
            return
        }
        problem = nil
        isBusy = true
        Task {
            defer { isBusy = false }
            let attempt = SignIn(server: server)
            do {
                let callback = try await browser.authenticate(using: attempt.page, callback: .customScheme(SignIn.scheme), additionalHeaderFields: [:])
                try finished(try await attempt.finish(callback))
            } catch let error as ASWebAuthenticationSessionError where error.code == .canceledLogin {
            } catch {
                problem = words(for: error)
            }
        }
    }
}
