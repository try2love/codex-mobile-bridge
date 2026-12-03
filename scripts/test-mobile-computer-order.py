"""Compile the production home-list ordering and recency helpers with isolated records."""
import os
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
WORK = ROOT / ".tmp/mobile-computer-order"
WORK.mkdir(parents=True, exist_ok=True)
JDK = (
    Path(os.environ["JAVA_HOME"])
    if os.environ.get("JAVA_HOME")
    else next((ROOT / ".local/tools/mobile/jdk").glob("*/Contents/Home"))
)

android = (ROOT / "mobile/android/src/io/github/try2love/codexbridge/MainActivity.java").read_text()
android_methods = (
    "String computerRecencyKey(",
    "long lastConnected(",
    "void requestConnection(",
    "void rememberSuccessfulConnection(",
    "void sortHomeComputers(",
    "List<String> recentComputers(",
)
methods = "\n".join(
    next(line.strip() for line in android.splitlines() if line.strip().startswith(prefix))
    for prefix in android_methods
)
java = r'''import java.util.*;

class JSONObject {
    final String deviceId;
    JSONObject(String deviceId) { this.deviceId = deviceId; }
    String optString(String key) { return deviceId; }
}
class GatewayChannels {
    static final Map<String, JSONObject> records = new HashMap<>();
    static JSONObject record(Object prefs, String address) { return records.get(address); }
}
class DshMobileStore {
    static List<String> ids(Object owner) { return Arrays.asList("old", "new"); }
}
class View {
    final String tag;
    View(String tag) { this.tag = tag; }
    Object getTag() { return tag; }
}
class Rows {
    final List<View> children = new ArrayList<>();
    int getChildCount() { return children.size(); }
    View getChildAt(int index) { return children.get(index); }
    void removeAllViews() { children.clear(); }
}
class ComputerOrderTests {
    static class Prefs {
        final Map<String, Long> values = new HashMap<>();
        long getLong(String key, long fallback) { return values.getOrDefault(key, fallback); }
        Prefs edit() { return this; }
        Prefs putLong(String key, long value) { values.put(key, value); return this; }
        void apply() {}
    }
    final Prefs prefs = new Prefs();
    final Rows homeComputers = new Rows();
    boolean userConnectionRequested;
    Set<String> saved() {
        return new LinkedHashSet<>(Arrays.asList("https://gateway-a", "https://gateway-b"));
    }
    void add(View card, Rows rows, int spacing) { rows.children.add(card); }
    METHODS

    void expectDirect(String... expected) {
        if (!recentComputers().equals(Arrays.asList(expected)))
            throw new AssertionError("Direct/DSH order: " + recentComputers());
    }
    void expectHome(String... expected) {
        List<String> actual = new ArrayList<>();
        for (View view : homeComputers.children) actual.add(view.tag);
        if (!actual.equals(Arrays.asList(expected))) throw new AssertionError("Home order: " + actual);
    }
    public static void main(String[] args) {
        ComputerOrderTests t = new ComputerOrderTests();
        String cloud = "https://" + "a".repeat(64) + ".cloud.codexbridge.invalid";
        t.prefs.values.put("last-opened:https://gateway-a", 100L);
        t.prefs.values.put("last-opened:https://gateway-b", 200L);
        t.prefs.values.put("last-opened:dsh:new", 300L);
        t.expectDirect("dsh:new", "https://gateway-b", "https://gateway-a", "dsh:old");

        for (String address : t.recentComputers()) t.homeComputers.children.add(new View(address));
        t.homeComputers.children.add(new View(cloud));
        t.prefs.values.put("recent-connected:" + cloud, 250L);
        t.sortHomeComputers();
        t.expectHome("dsh:new", cloud, "https://gateway-b", "https://gateway-a", "dsh:old");

        GatewayChannels.records.put("https://gateway-a", new JSONObject("device-a"));
        GatewayChannels.records.put("https://gateway-a-next", new JSONObject("device-a"));
        t.prefs.values.put("recent-connected:device-a", 400L);
        t.sortHomeComputers();
        t.expectHome("https://gateway-a", "dsh:new", cloud, "https://gateway-b", "dsh:old");
        if (t.lastConnected("https://gateway-a-next") != 400)
            throw new AssertionError("Connection-channel identity did not retain recency");
        t.prefs.values.put("recent-connected:https://gateway-a", 450L);
        if (t.lastConnected("https://gateway-a") != 450)
            throw new AssertionError("Enrollment hid a newer address connection behind an older device record");
        t.prefs.values.remove("recent-connected:https://gateway-a");

        t.requestConnection(false);
        t.rememberSuccessfulConnection(cloud);
        if (t.lastConnected(cloud) != 250) throw new AssertionError("Background work changed recency");
        t.requestConnection(true);
        t.rememberSuccessfulConnection(cloud);
        long connected = t.lastConnected(cloud);
        if (connected <= 400) throw new AssertionError("Successful user connection was not recorded");
        t.sortHomeComputers();
        t.expectHome(cloud, "https://gateway-a", "dsh:new", "https://gateway-b", "dsh:old");
        t.rememberSuccessfulConnection("https://gateway-b");
        if (t.lastConnected("https://gateway-b") != 200)
            throw new AssertionError("A consumed connection intent was reused");

        t.prefs.values.put("recent-connected:device-a", connected);
        t.sortHomeComputers();
        t.expectHome(cloud, "https://gateway-a", "dsh:new", "https://gateway-b", "dsh:old");
        if (t.saved().size() != 2) throw new AssertionError("Cloud/DSH entered direct-gateway storage");
        System.out.println("Android: mixed home order, legacy recency, stable device identity, user intent and ties passed");
    }
}
'''.replace("METHODS", methods)
(WORK / "ComputerOrderTests.java").write_text(java)
subprocess.run(
    [str(JDK / "bin/javac"), "-d", str(WORK), str(WORK / "ComputerOrderTests.java")],
    check=True,
)
subprocess.run([str(JDK / "bin/java"), "-cp", str(WORK), "ComputerOrderTests"], check=True)

ios = (ROOT / "mobile/ios/BridgePreview/App.swift").read_text()
start = ios.index("    private var pendingRecentConnection: String?")
end = ios.index("    private func renderHomeComputers()", start)
helpers = ios[start:end].replace("private ", "")
cloud_source = (ROOT / "mobile/ios/BridgePreview/CloudAccount.swift").read_text()
archive_start = cloud_source.index("    static func isArchiveOrigin(")
archive_end = cloud_source.index("    init?(value:", archive_start)
archive_helper = cloud_source[archive_start:archive_end]
swift = r'''import Foundation

enum DshMobileStore { static var ids = ["old", "new"] }
struct CloudConnection { ARCHIVE_HELPER }
final class Defaults {
    var values: [String: Double] = [:]
    func object(forKey key: String) -> Any? { values[key] }
    func double(forKey key: String) -> Double { values[key] ?? 0 }
    func set(_ value: Double, forKey key: String) { values[key] = value }
}
final class ComputerOrderTests {
    var saved = ["https://gateway-a", "https://gateway-b"]
    let defaults: Defaults
    var pageReady = true
    var cloudLastDirectory: [String: Any]?
    var hideUnpairedCloudDevices = true
    var records: [String: [String: Any]] = [:]
    init(_ defaults: Defaults) { self.defaults = defaults }
    func channelRecord(_ address: String) -> [String: Any]? { records[address] }
    HELPERS
}

let defaults = Defaults()
let t = ComputerOrderTests(defaults)
let cloud = "https://" + String(repeating: "a", count: 64) + ".cloud.codexbridge.invalid"
let disabled = "https://" + String(repeating: "b", count: 64) + ".cloud.codexbridge.invalid"
let pending = "https://" + String(repeating: "c", count: 64) + ".cloud.codexbridge.invalid"
let revoked = "https://" + String(repeating: "d", count: 64) + ".cloud.codexbridge.invalid"
defaults.set(0.1, forKey: "last-opened:https://gateway-a")
defaults.set(0.2, forKey: "last-opened:https://gateway-b")
defaults.set(0.3, forKey: "last-opened:dsh:new")
precondition(t.recentComputers == ["dsh:new", "https://gateway-b", "https://gateway-a", "dsh:old"])

t.cloudLastDirectory = ["devices": [
    ["profile": "p", "gateway": ["id": "active"], "status": "active", "archiveOrigin": cloud],
    ["profile": "p", "gateway": ["id": "disabled"], "status": "disabled", "archiveOrigin": disabled],
    ["profile": "p", "gateway": ["id": "pending"], "status": "pending", "archiveOrigin": pending],
    ["profile": "p", "gateway": ["id": "unpaired"], "status": "unpaired"],
    ["profile": "p", "gateway": ["id": "revoked"], "status": "revoked", "archiveOrigin": revoked]
]]
defaults.set(250.0, forKey: "recent-connected:" + cloud)
precondition(t.recentComputers == ["dsh:new", cloud, "https://gateway-b", "https://gateway-a", "dsh:old", disabled])
precondition(t.homeCloudDevices.count == 2)
t.hideUnpairedCloudDevices = false
precondition(t.homeCloudDevices.count == 5)
t.hideUnpairedCloudDevices = true

t.records["https://gateway-a"] = ["deviceId": "device-a"]
t.records["https://gateway-a-next"] = ["deviceId": "device-a"]
defaults.set(400.0, forKey: "recent-connected:device-a")
precondition(t.lastComputerConnection("https://gateway-a-next") == 400)
precondition(t.recentComputers.first == "https://gateway-a")
defaults.set(450.0, forKey: "recent-connected:https://gateway-a")
precondition(t.lastComputerConnection("https://gateway-a") == 450,
             "Enrollment must retain a newer address connection when the stable device record is older")
defaults.values.removeValue(forKey: "recent-connected:https://gateway-a")
t.rememberRecentConnection()
precondition(t.lastComputerConnection(cloud) == 250)
t.pendingRecentConnection = cloud
t.recentAuthenticated = true
t.recentDocumentFailed = true
t.rememberRecentConnection()
precondition(t.lastComputerConnection(cloud) == 250 && t.pendingRecentConnection == cloud)
t.recentDocumentFailed = false
t.recentAuthenticated = false
t.rememberRecentConnection()
precondition(t.lastComputerConnection(cloud) == 250 && t.pendingRecentConnection == cloud)
t.recentAuthenticated = true
t.pageReady = false
t.rememberRecentConnection()
precondition(t.lastComputerConnection(cloud) == 250 && t.pendingRecentConnection == cloud)
t.pageReady = true
t.rememberRecentConnection()
let connected = t.lastComputerConnection(cloud)
precondition(connected > 400 && t.pendingRecentConnection == nil)
precondition(t.recentComputers.first == cloud)
t.rememberRecentConnection()
precondition(t.lastComputerConnection(cloud) == connected)
defaults.set(connected, forKey: "recent-connected:device-a")
precondition(t.recentComputers.prefix(2) == ["https://gateway-a", cloud])
precondition(t.saved.count == 2)
print("iOS: mixed home order, pairing filter, legacy units, stable identity, consumed intent and ties passed")
'''.replace("HELPERS", helpers).replace("ARCHIVE_HELPER", archive_helper)
(WORK / "main.swift").write_text(swift)
subprocess.run(
    [
        "xcrun",
        "swiftc",
        "-module-cache-path",
        str(WORK / "cache"),
        str(WORK / "main.swift"),
        "-o",
        str(WORK / "swift-tests"),
    ],
    check=True,
)
subprocess.run([str(WORK / "swift-tests")], check=True)
