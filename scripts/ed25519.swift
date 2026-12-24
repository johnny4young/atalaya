#!/usr/bin/swift
// Does on a Mac what scripts/feed.sh asks of openssl elsewhere: the one there has no Ed25519.
// Usage: scripts/ed25519.swift public | sign <file> | verify <file> <signature>
// UPDATE_KEY is the private half, in base64.
import CryptoKit
import Foundation

func fail(_ why: String) -> Never {
    FileHandle.standardError.write(Data((why + "\n").utf8))
    exit(1)
}

let asked = Array(CommandLine.arguments.dropFirst())
let kept = ProcessInfo.processInfo.environment["UPDATE_KEY"] ?? ""
guard let seed = Data(base64Encoded: kept, options: .ignoreUnknownCharacters),
    let key = try? Curve25519.Signing.PrivateKey(rawRepresentation: seed)
else { fail("UPDATE_KEY is not a key") }

switch (asked.first, asked.count) {
case ("public", 1):
    print(key.publicKey.rawRepresentation.base64EncodedString())
case ("sign", 2):
    let file = try Data(contentsOf: URL(fileURLWithPath: asked[1]))
    print(try key.signature(for: file).base64EncodedString())
case ("verify", 3):
    let file = try Data(contentsOf: URL(fileURLWithPath: asked[1]))
    guard let signature = Data(base64Encoded: asked[2]),
        key.publicKey.isValidSignature(signature, for: file)
    else { fail("the signature is not valid") }
default:
    fail("public, sign <file> or verify <file> <signature>")
}
