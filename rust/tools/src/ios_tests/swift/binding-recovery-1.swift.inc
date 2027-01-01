
let address = CommandLine.arguments[1]
private let scoped = DeviceBinding.Credential(name: "codex_mobile_session_0123456789abcdef01234567", token: "valid-device-binding")
func mode(_ value: String) async throws {
    _ = try await URLSession.shared.data(from: URL(string: address + "/control/" + value)!)
}
private func check(_ address: String, _ credential: DeviceBinding.Credential, _ expected: Bool?) async {
    let actual = await DeviceBinding.verify(address, credential); precondition(actual == expected)
}
Task {
    await check(address, scoped, true)
    try await mode("wrong-name")
    await check(address, scoped, false)
    try await mode("revoked")
    await check(address, scoped, false)
    try await mode("redirect")
    await check(address, scoped, nil)
    try await mode("oversize")
    await check(address, scoped, nil)
    try await mode("valid")
    let relay = DeviceBinding.Credential(name: "codex_mobile_session", token: "valid-device-binding")
    await check(address + "/d/fixture", relay, true)
    try await mode("legacy")
    await check(address, relay, true)
    await check(address, scoped, false)
    print("iOS binding validation passed")
    exit(0)
}
dispatchMain()
