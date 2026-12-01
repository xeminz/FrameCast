<p align="center">
  <img src="app-icon.png" width="128" alt="FrameCast-Symbol">
</p>

<h1 align="center">FrameCast</h1>

<p align="center">
  Dein iPhone-Bildschirm in einem eigenen Fenster auf dem Windows-PC, im passenden Geräterahmen.
</p>

---

FrameCast ist ein AirPlay-Empfänger für Windows. Er zeigt das gespiegelte iPhone nicht in einem nackten Videofenster an, sondern in einem randlosen Fenster, das wie ein iPhone aussieht.

## Funktionen

- **Live-Spiegelung** über AirPlay (Bildschirmsynchronisierung im Kontrollzentrum), H.264 und H.265
- **Passender Rahmen je nach Modell:** Dynamic Island, Notch oder Home-Button, automatisch erkannt
- **Hoch- und Querformat:** Das Fenster dreht sich mit, wenn du das iPhone drehst
- **Bluetooth-Erkennung:** Verbindet sich dein gekoppeltes iPhone per Bluetooth, holt FrameCast sein Fenster nach vorne
- Wartebildschirm mit Anleitung, „Immer im Vordergrund“, klein und schnell (Tauri und Rust, ca. 2 MB Installer)

FrameCast ist nur zum **Ansehen** gedacht. iOS erlaubt keine Fernsteuerung des iPhones von einem Windows-PC aus.

## Wie es funktioniert

```
iPhone ──AirPlay (WLAN)──▶ UxPlay ──JPEG pro Bild, TCP 127.0.0.1:50555──▶ FrameCast (Rust)
                                                                              │
                                    Fenster (<img>) ◀──MJPEG, 127.0.0.1:50556─┘
```

- [UxPlay](https://github.com/FDH2/UxPlay) ist der AirPlay-Empfänger. FrameCast startet ihn im Hintergrund und lässt ihn jedes Bild als JPEG an einen lokalen Port schicken.
- Der Rust-Teil liest die Bilder aus, erkennt Hoch- oder Querformat und liefert sie als MJPEG-Strom an das Fenster.
- Das Gerätemodell (z. B. `iPhone17,1`) meldet das iPhone beim Verbinden. Daraus wählt FrameCast den Rahmen.

## Voraussetzungen

- Windows 10 oder 11 (64 Bit)
- iPhone und PC im **selben WLAN** (oder der PC im Hotspot des iPhones)
- **UxPlay** und GStreamer über [MSYS2](https://www.msys2.org). FrameCast bringt UxPlay nicht mit.

### UxPlay einrichten (einmalig)

1. MSYS2 installieren:
   ```powershell
   winget install --id MSYS2.MSYS2 -e
   ```
2. Im **MSYS2 UCRT64**-Terminal die Pakete installieren:
   ```bash
   pacman -Syu
   pacman -S --needed git mingw-w64-ucrt-x86_64-{cmake,gcc,ninja,libplist,gstreamer,gst-plugins-base,gst-plugins-good,gst-plugins-bad,gst-libav}
   ```
3. UxPlay bauen:
   ```bash
   mkdir -p ~/src && cd ~/src
   git clone --depth 1 https://github.com/FDH2/UxPlay.git
   cd UxPlay && mkdir build && cd build
   cmake -G Ninja .. && ninja
   ```

FrameCast sucht `uxplay.exe` unter `C:\msys64\home\<Benutzer>\src\UxPlay\build\`. Einen anderen Ort kannst du über die Umgebungsvariable `UXPLAY_EXE` angeben.
Liegen die MSYS2-Bibliotheken woanders, gibst du sie mit `MSYS_UCRT_BIN` an (Standard: `C:\msys64\ucrt64\bin`).

## Benutzen

1. FrameCast starten.
2. Am iPhone das Kontrollzentrum öffnen, auf **Bildschirmsynchronisierung** tippen und **FrameCast** wählen.
3. Beim ersten Start fragt die Windows-Firewall nach `uxplay.exe`: **Privates Netzwerk erlauben**.

Taucht „FrameCast“ am iPhone nicht auf, liegt es fast immer an der Firewall, oder das WLAN ist in Windows als „Öffentliches Netzwerk“ eingestellt.

## Selbst bauen

Du brauchst [Rust](https://rustup.rs), [Node.js](https://nodejs.org) und die [Tauri-Voraussetzungen für Windows](https://tauri.app/start/prerequisites/).

```powershell
npm install
npm run dev      # App im Entwicklungsmodus starten
npm run build    # Installer bauen (NSIS)
```

Tipp: Liegt das Projekt in einem sehr tief verschachtelten Ordner, kann der Windows-Linker an der 260-Zeichen-Grenze scheitern.
Dann leg in `src-tauri/.cargo/config.toml` einen kurzen Build-Ordner fest:

```toml
[build]
target-dir = "C:/build/framecast"
```

## Projektstruktur

```
ui/                 Oberfläche (HTML, CSS, JS): Geräterahmen, Wartebildschirm
src-tauri/src/lib.rs  UxPlay starten, Bilder empfangen, MJPEG-Server, Bluetooth-Erkennung
src-tauri/tauri.conf.json  Fenster- und Build-Einstellungen
```

## Grenzen

- Nur Ansehen, keine Steuerung (siehe oben)
- Das iPhone muss entsperrt sein, um die Spiegelung zu starten
- Das Bild geht über WLAN. Bluetooth dient nur zur Erkennung, ob das iPhone in der Nähe ist.
- Zwischenschritt über JPEG statt direkter Video-Dekodierung im Fenster: einfach, aber mit etwas mehr CPU-Last

## Lizenz

MIT, siehe [LICENSE](LICENSE). UxPlay ist ein eigenständiges Projekt unter GPL-3.0 und wird von FrameCast nur als separates Programm aufgerufen.

FrameCast steht in keiner Verbindung zu Apple. iPhone und AirPlay sind Marken von Apple Inc.
