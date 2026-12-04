// CryptoKit is part of macOS; no third-party package or private key is needed.
import Foundation
import CryptoKit

let args = CommandLine.arguments
guard args.count == 4,
      let rawKey = Data(base64Encoded: args[1]),
      let signature = Data(base64Encoded: args[3]) else {
    fatalError("Usage: verify_update PUBLIC_KEY FILE SIGNATURE")
}
let key = try Curve25519.Signing.PublicKey(rawRepresentation: rawKey)
let data = try Data(contentsOf: URL(fileURLWithPath: args[2]))
guard key.isValidSignature(signature, for: data) else {
    fputs("Signature does not match the public key in the application.\n", stderr)
    exit(1)
}
