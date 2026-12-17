pragma Singleton
pragma ComponentBehavior: Bound

import QtCore
import QtQuick
import Quickshell
import Quickshell.Io

QtObject {
    id: root

    readonly property string homeDir: {
        const envHome = Quickshell.env("HOME");
        if (envHome && envHome.length > 0)
            return envHome.replace(/\/+$/, "");
        return String(StandardPaths.writableLocation(StandardPaths.HomeLocation))
            .replace(/^file:\/\//, "").replace(/\/+$/, "");
    }

    property string activeQuery: ""
    property var results: []
    property bool searching: false

    property Timer debounceTimer: Timer {
        interval: 110
        repeat: false
        onTriggered: root.runSearch()
    }

    property Process searchProcess: Process {
        stdout: StdioCollector {
            waitForEnd: true
            onStreamFinished: root.parseResults(text)
        }
        onExited: {
            root.searching = false;
        }
    }

    function search(query: string): void {
        const trimmed = String(query || "").trim();
        if (trimmed === activeQuery && (results.length > 0 || trimmed.length < 2))
            return;
        activeQuery = trimmed;
        if (trimmed.length < 2) {
            debounceTimer.stop();
            if (searchProcess.running)
                searchProcess.running = false;
            results = [];
            searching = false;
            return;
        }
        debounceTimer.restart();
    }

    function clear(): void {
        debounceTimer.stop();
        if (searchProcess.running)
            searchProcess.running = false;
        activeQuery = "";
        results = [];
        searching = false;
    }

    function runSearch(): void {
        if (activeQuery.length < 2 || homeDir.length === 0) {
            results = [];
            searching = false;
            return;
        }
        if (searchProcess.running)
            searchProcess.running = false;
        searching = true;
        searchProcess.command = [
            "fd",
            "--fixed-strings",
            "--ignore-case",
            "--max-results", "16",
            "--max-depth", "5",
            "--color", "never",
            "--exclude", ".git",
            "--exclude", ".cache",
            "--exclude", "node_modules",
            "--exclude", ".cargo",
            "--exclude", ".local",
            "--exclude", ".npm",
            "--exclude", ".mozilla",
            "--exclude", ".config/BraveSoftware",
            "--exclude", ".venv",
            "--exclude", "__pycache__",
            "--exclude", "target",
            "--",
            activeQuery,
            homeDir
        ];
        searchProcess.running = true;
    }

    function parseResults(raw: string): void {
        const lines = String(raw || "").split("\n").map(line => line.trim()).filter(line => line.length > 0);
        const parsed = [];
        const prefix = homeDir + "/";
        for (const line of lines) {
            const isDir = line.endsWith("/");
            const cleanPath = isDir ? line.slice(0, -1) : line;
            const slash = cleanPath.lastIndexOf("/");
            const name = slash >= 0 ? cleanPath.slice(slash + 1) : cleanPath;
            const parentPath = slash > 0 ? cleanPath.slice(0, slash) : "/";
            let displayParent = parentPath;
            if (displayParent === homeDir)
                displayParent = "~";
            else if (displayParent.startsWith(prefix))
                displayParent = "~/" + displayParent.slice(prefix.length);
            parsed.push({
                "kind": isDir ? "folder" : "file",
                "name": name,
                "subtitle": displayParent,
                "path": cleanPath,
                "parentPath": parentPath,
                "isDir": isDir
            });
        }
        parsed.sort((a, b) => {
            if (a.isDir !== b.isDir)
                return a.isDir ? -1 : 1;
            const aDepth = a.path.split("/").length;
            const bDepth = b.path.split("/").length;
            if (aDepth !== bDepth)
                return aDepth - bDepth;
            return a.name.localeCompare(b.name);
        });
        results = parsed;
    }

    function openItem(item, revealInManager: bool): void {
        if (!item || !item.path)
            return;
        const terminal = Quickshell.env("KESTREL_TERMINAL") || "ghostty";
        if (item.isDir || revealInManager) {
            const target = item.isDir ? item.path : (item.parentPath || homeDir);
            Quickshell.execDetached(["uwsm", "app", "--", terminal, "-e", "lf", target]);
        } else {
            Quickshell.execDetached(["uwsm", "app", "--", "xdg-open", item.path]);
        }
        BarModeService.closeIf("find");
    }
}
