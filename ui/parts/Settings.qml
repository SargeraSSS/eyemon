import QtQuick
import Quickshell
import Quickshell.Io

Scope {
  id: root

  property string dir: (Quickshell.env("XDG_CONFIG_HOME") || Quickshell.env("HOME") + "/.config") + "/eyemon"
  readonly property var skins: ["eye", "ascii", "distro"]
  readonly property string skin: skins.includes(store.skin) ? store.skin : "eye"
  readonly property bool statusColors: store.statusColors
  readonly property bool sound: store.sound
  readonly property string monitor: store.monitor
  readonly property int fps: Math.max(5, Math.min(240, store.fps))

  function set(key, value) {
    store[key] = value
    file.writeAdapter()
  }

  function nextSkin() {
    set("skin", skins[(skins.indexOf(skin) + 1) % skins.length])
  }

  FileView {
    id: file
    path: root.dir + "/ui.json"
    printErrors: false
    watchChanges: true
    atomicWrites: true
    onFileChanged: reload()
    onSaved: {
      watchChanges = false
      watchChanges = true
    }
    onLoadFailed: error => {
      if (error === FileViewError.FileNotFound) Qt.callLater(file.writeAdapter)
    }

    JsonAdapter {
      id: store
      property string skin: "eye"
      property bool statusColors: true
      property bool sound: false
      property string monitor: ""
      property int fps: 30
    }
  }
}
