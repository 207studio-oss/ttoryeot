import Foundation
import CoreText
import PDFKit
import CHWPCore

@main
struct RendererSmoke {
    static func main() throws {
        let args = CommandLine.arguments
        if args.count == 3 && args[1] == "system-fonts" {
            let input = try Data(contentsOf: URL(fileURLWithPath: args[2]))
            try checkSystemFontExtraction(input)
            return
        }
        if args.count >= 5 && args[1] == "render" {
            let input = try Data(contentsOf: URL(fileURLWithPath: args[2]))
            let font = try Data(contentsOf: URL(fileURLWithPath: args[3]))
            let output = try Ttoryeot.render(data: input, password: args.count > 5 ? args[5] : nil,
                                             fonts: [font])
            let pdf = try checkPDF(output)
            if args.count > 6 {
                let text = pdf.string?.filter { !$0.isWhitespace } ?? ""
                guard text.contains(args[6]), args.count < 8 || output.pages == Int(args[7]) else {
                    fatalError("Public PDF is missing expected text or page count")
                }
            }
            try output.pdf.write(to: URL(fileURLWithPath: args[4]))
            print("pages=\(output.pages) warnings=\(output.warnings.count) providedFaces=\(output.fontFaces.provided) documentEmbeddedFaces=\(output.fontFaces.documentEmbedded) textCharacters=\(pdf.string?.count ?? 0)")
            return
        }
        guard args.count == 7 && args[1] == "fixtures" else {
            fatalError("fixtures <hwpx> <encrypted-hwp> <unsupported-hwp> <font> <output-dir> or render <document> <font> <pdf> [password]")
        }
        let hwpx = try Data(contentsOf: URL(fileURLWithPath: args[2]))
        let hwp = try Data(contentsOf: URL(fileURLWithPath: args[3]))
        let unsupported = try Data(contentsOf: URL(fileURLWithPath: args[4]))
        let font = try Data(contentsOf: URL(fileURLWithPath: args[5]))
        let outputDirectory = URL(fileURLWithPath: args[6], isDirectory: true)
        try FileManager.default.createDirectory(at: outputDirectory, withIntermediateDirectories: true)

        guard hwp_core_abi_version() == UInt32(HWP_CORE_ABI_VERSION) else {
            fatalError("Parser ABI version does not match")
        }
        var parserResult = HwpCoreBuf(ptr: nil, len: 0)
        let parserStatus = hwpx.withUnsafeBytes { bytes in
            hwp_core_parse(bytes.baseAddress?.assumingMemoryBound(to: UInt8.self), bytes.count,
                           &parserResult)
        }
        guard parserStatus == 0, let parserBytes = parserResult.ptr, parserResult.len >= 4,
              Data(bytes: parserBytes, count: 4) == Data("HWPC".utf8) else {
            fatalError("Parser and renderer could not share the library")
        }
        hwp_core_buf_free(parserResult)

        let result = try Ttoryeot.render(data: hwpx, fonts: [font])
        let pdf = try checkPDF(result)
        try checkFixtureTextOrder(pdf)
        guard result.fontFaces.provided > 0, hasTableColors(pdf) else {
            fatalError("HWPX PDF is missing the expected font or table")
        }
        try result.pdf.write(to: outputDirectory.appendingPathComponent("synthetic-hwpx.pdf"))
        try expectFailure("PasswordProtected") { try Ttoryeot.render(data: hwp, fonts: [font]) }
        try expectFailure("WrongPassword") { try Ttoryeot.render(data: hwp, password: "", fonts: [font]) }
        try expectFailure("WrongPassword") { try Ttoryeot.render(data: hwp, password: "wrong", fonts: [font]) }
        try expectFailure("UnsupportedEncryption") { try Ttoryeot.render(data: unsupported, fonts: [font]) }
        let decrypted = try Ttoryeot.render(data: hwp, password: "12345", fonts: [font])
        let decryptedPDF = try checkPDF(decrypted)
        guard decryptedPDF.string?.contains("EncryptVersion") == true else {
            fatalError("HWP PDF is missing expected text")
        }
        try decrypted.pdf.write(to: outputDirectory.appendingPathComponent("synthetic-hwp.pdf"))
        print("HWPX pages=\(result.pages), HWP pages=\(decrypted.pages); parser, table text, passwords and unsupported encryption verified")
    }

    struct WrongTextOrder: Error {
        let page: Int
        let expected: String
        let actual: String
    }

    static func checkSystemFontExtraction(_ input: Data) throws {
        let families = ["Apple SD Gothic Neo", "AppleMyungjo", "Times New Roman", "Helvetica Neue"]
        var seen = Set<URL>()
        let urls = families.flatMap { family -> [URL] in
            let descriptor = CTFontDescriptorCreateWithAttributes(
                [kCTFontFamilyNameAttribute: family] as CFDictionary
            )
            let matches = CTFontDescriptorCreateMatchingFontDescriptors(descriptor, nil)
                as? [CTFontDescriptor] ?? []
            return matches.compactMap { CTFontDescriptorCopyAttribute($0, kCTFontURLAttribute) as? URL }
                .sorted { $0.path < $1.path }
                .filter { FileManager.default.isReadableFile(atPath: $0.path) && seen.insert($0).inserted }
        }
        guard urls.first?.lastPathComponent == "AppleSDGothicNeo.ttc" else {
            fatalError("The Apple SD Gothic Neo fallback is required for this test")
        }
        let fonts = try urls.map { try Data(contentsOf: $0) }
        let output = try Ttoryeot.render(data: input, fonts: fonts)
        let pdf = try checkPDF(output)
        guard pdf.pageCount == 11 else {
            fatalError("Expected 11 HWPX pages, got \(pdf.pageCount)")
        }
        for index in 0..<pdf.pageCount {
            let heading = "SECTION_\(index)"
            let actual = pdf.page(at: index)?.string ?? ""
            guard actual.split(whereSeparator: \.isNewline).first == Substring(heading) else {
                throw WrongTextOrder(page: index + 1, expected: heading, actual: actual)
            }
        }
        guard pdf.page(at: 0)?.string == "SECTION_0\nALP\nHA\nBET\nA",
              pdf.page(at: 2)?.string?.precomposedStringWithCanonicalMapping.contains("나Z") == true,
              hasTableColors(pdf) else {
            fatalError("System-font extraction lost the wrapped table or Hangul content")
        }
        print("System fonts: exact headings on all 11 pages, wrapped table text and Hangul verified")
    }

    static func checkFixtureTextOrder(_ pdf: PDFDocument) throws {
        guard pdf.pageCount == 11 else {
            fatalError("Expected 11 HWPX pages, got \(pdf.pageCount)")
        }
        for index in 0..<pdf.pageCount {
            let heading = "SECTION_\(index)"
            let suffix = index == 0 ? "ALPHABETA" : index == 2 ? "Z" : ""
            let expected = heading + suffix
            let actual = pdf.page(at: index)?.string ?? ""
            guard actual.split(whereSeparator: \.isNewline).first == Substring(heading),
                  actual.filter({ !$0.isWhitespace }) == expected else {
                throw WrongTextOrder(page: index + 1, expected: expected, actual: actual)
            }
        }
    }

    static func checkPDF(_ output: Ttoryeot.Output) throws -> PDFDocument {
        guard let pdf = PDFDocument(data: output.pdf), pdf.pageCount == output.pages, output.pages > 0 else {
            fatalError("PDFKit could not open the PDF or page count differs")
        }
        return pdf
    }

    static func hasTableColors(_ pdf: PDFDocument) -> Bool {
        guard let page = pdf.page(at: 0) else { return false }
        let bounds = page.bounds(for: .mediaBox)
        let width = Int(bounds.width), height = Int(bounds.height)
        guard width > 0, height > 0 else { return false }
        var pixels = [UInt8](repeating: 255, count: width * height * 4)
        return pixels.withUnsafeMutableBytes { bytes in
            guard let context = CGContext(
                data: bytes.baseAddress, width: width, height: height, bitsPerComponent: 8,
                bytesPerRow: width * 4, space: CGColorSpaceCreateDeviceRGB(),
                bitmapInfo: CGBitmapInfo.byteOrder32Big.rawValue | CGImageAlphaInfo.premultipliedLast.rawValue
            ) else { return false }
            context.setFillColor(CGColor(gray: 1, alpha: 1))
            context.fill(CGRect(x: 0, y: 0, width: width, height: height))
            page.draw(with: .mediaBox, to: context)
            var fill = 0, border = 0
            for offset in stride(from: 0, to: bytes.count, by: 4) {
                let r = Int(bytes[offset]), g = Int(bytes[offset + 1]), b = Int(bytes[offset + 2])
                if (210...240).contains(r), g >= r + 4, b >= r + 2, b < g { fill += 1 }
                if r < 100, g > r + 20, b > r + 10, b < g { border += 1 }
            }
            return fill > 100 && border > 4
        }
    }

    static func expectFailure(_ kind: String, operation: () throws -> Ttoryeot.Output) throws {
        do {
            _ = try operation()
            fatalError("Expected \(kind)")
        } catch let error as Ttoryeot.Failure {
            guard error.kind == kind else { throw error }
        }
    }
}
