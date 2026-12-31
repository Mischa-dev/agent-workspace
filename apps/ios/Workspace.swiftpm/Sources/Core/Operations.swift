// The v2 HTTP edge takes the request ID in a header. Only the input is a JSON body.
// Keep these projections small until there's a generated native client.
struct Write<Input: Equatable>: Equatable, Identifiable {
    let id: String
    let input: Input

    var headers: [String: String] { ["Idempotency-Key": id] }
}

struct MessageSend: Encodable, Equatable {
    let conversationId: String
    let text: String
    let replyToMessageId: String?
}

struct TaskUpdate: Encodable, Equatable {
    let taskId: String
    let status: String
    let expectedVersion: Int
}

// A ticket names restricted roots separately from spaces, including private channels.
struct Hears: Decodable, Equatable {
    var workspaces: Set<String>
    var spaces: Set<String>
    var conversations: Set<String>
}

// docs/contracts/live.md. Read only the durable envelope and the IDs we use.
// Message text comes from a scoped read, never from the event log.
struct LiveFrame: Decodable, Equatable {
    let type: String
    let position: String
    let event: Event

    struct Event: Decodable, Equatable {
        let eventID: String
        let type: String
        let payload: Payload

        enum CodingKeys: String, CodingKey {
            case eventID = "event_id"
            case type, payload
        }
    }

    struct Payload: Decodable, Equatable {
        var conversationId: String?
        var messageId: String?
        var authorActorId: String?
        var clientMessageId: String?
    }
}

struct ResumePage: Decodable, Equatable {
    let position: String
    let more: Bool
    let resync: Bool
    let hears: Hears
    let events: [LiveFrame]
}
