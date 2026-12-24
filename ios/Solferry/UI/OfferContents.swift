import SwiftUI
import UIKit

/// What an offer holds: a row per file or folder with its picture or icon, and how many more there are. A lone
/// picture gets a larger preview in its own shape.
struct OfferContents: View {
    @Environment(\.palette) private var palette
    let incoming: Incoming
    private let pictures: [UIImage?]
    /// A single picture is drawn in its own shape at this height, within these widths.
    private let pictureHeight = 72.0
    private let pictureAspect = (3.0 / 4.0)...(16.0 / 9.0)
    private let thumb = 36.0

    init(incoming: Incoming) {
        self.incoming = incoming
        pictures = incoming.items.map { $0.preview.flatMap(UIImage.init(data:)) }
    }

    var body: some View {
        if incoming.items.count == 1, incoming.moreItems == 0, let item = incoming.items.first, let picture = pictures.first ?? nil {
            row(item.name) {
                Image(uiImage: picture)
                    .resizable()
                    .scaledToFill()
                    .frame(width: pictureHeight * aspect(of: picture), height: pictureHeight)
                    .clipShape(RoundedRectangle(cornerRadius: RadiusTokens.floor, style: .continuous))
            }
        } else {
            VStack(alignment: .leading, spacing: SpaceTokens.xs) {
                ForEach(Array(incoming.items.enumerated()), id: \.offset) { index, item in
                    row(item.name) { thumbnail(item, pictures[index]) }
                }
                if incoming.moreItems > 0 {
                    Text("and \(Int(incoming.moreItems)) more")
                        .foregroundStyle(palette.inkMuted)
                        .padding(.leading, thumb + SpaceTokens.sm)
                }
            }
        }
    }

    private func row(_ name: String, @ViewBuilder picture: () -> some View) -> some View {
        HStack(spacing: SpaceTokens.sm) {
            picture()
            Text(name).lineLimit(1).truncationMode(.middle)
            Spacer(minLength: 0)
        }
    }

    private func aspect(of picture: UIImage) -> Double {
        let ratio = picture.size.width / max(picture.size.height, 1)
        return min(max(ratio, pictureAspect.lowerBound), pictureAspect.upperBound)
    }

    @ViewBuilder
    private func thumbnail(_ item: IncomingItem, _ picture: UIImage?) -> some View {
        if let picture {
            Image(uiImage: picture)
                .resizable()
                .scaledToFill()
                .frame(width: thumb, height: thumb)
                .clipShape(RoundedRectangle(cornerRadius: RadiusTokens.floor, style: .continuous))
        } else {
            Icon(item.isDir ? .folder : fileGlyph(item.name), tint: palette.inkMuted, size: 22)
                .frame(width: thumb, height: thumb)
        }
    }
}
