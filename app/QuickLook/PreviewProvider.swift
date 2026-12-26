import QuickLookUI
import UniformTypeIdentifiers

/// Quick Look's preview of a `.notvm` file: the screen the machine last had, its name and what it is made of, all read
/// from the front of the archive.
@objc(NotvmPreviewProvider)
final class PreviewProvider: QLPreviewProvider, QLPreviewingController {
    func providePreview(for request: QLFilePreviewRequest) async throws -> QLPreviewReply {
        guard let preview = MachinePreview.read(request.fileURL) else {
            throw CocoaError(.fileReadCorruptFile)
        }
        return QLPreviewReply(dataOfContentType: .html, contentSize: CGSize(width: 560, height: 460)) { reply in
            if let picture = preview.picture {
                reply.attachments["screen"] = QLPreviewReplyAttachment(data: picture, contentType: .png)
            }
            reply.stringEncoding = .utf8
            return Data(preview.html.utf8)
        }
    }
}
