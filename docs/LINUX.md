# Die Linux-Edition des Rustrackers

Dieses Dokument beschreibt, wie der Rustracker nativ unter Linux läuft: derselbe Renderer wie
in der Framebuffer-Edition des Browsers, in einem X11-Fenster, mit Ton über ALSA. Wie bei der
DOS- und der UEFI-Edition kommt das Programm ohne fremde Bibliotheken aus. Das X11-Protokoll
spricht es selbst über den Socket des Displays, statt Xlib oder xcb zu benutzen. ALSAs
Bibliothek `libasound.so.2` lädt es erst beim Start; fehlt sie, spielt es stumm.

## Überblick

| Datei | Aufgabe |
|---|---|
| `linux/main.rs` | Optionen, Song, Hauptschleife: Mischen in Blöcken, Übergabe an den Renderer, Bilder, Tasten, Maus, Benchmark |
| `linux/x11.rs` | X11-Client von Hand: Verbindung, Xauthority, Fenster, Bilder über MIT-SHM oder `PutImage`, Tastaturbelegung, Events, Vollbild |
| `linux/alsa.rs` | `libasound.so.2` per `dlopen`, Gerät öffnen, schreiben, Verzögerung abfragen |
| `linux/test.sh`, `linux/x11_test.py`, `linux/fake_asound.c` | Test in Xvfb mit einem falschen `libasound`, der in eine WAV-Datei schreibt |
| `linux/package.sh`, `linux/README.TXT` | `rustracker-linux.tar.gz` für die Webseite |

Das Programm ist ein gewöhnliches Cargo-Binary des Crates (`[[bin]] rustracker`). Replayer,
FFT und Renderer kommen unverändert aus `src/`, über dieselben Funktionen der API, die im
Browser das JavaScript aufruft (`mp_render`, `vis_commit`, `vis_frame`, `vis_key`,
`vis_pointer`). Nativ hat der Renderer Platz für 1920 × 1200 Pixel wie in der UEFI-Edition;
im Browser bleibt es bei gut einer Million.

## Bauen und starten

```sh
cargo build --release --bin rustracker
target/release/rustracker                 # "Neon Techno", eingebaut
target/release/rustracker song.mod --size 1920x1080
```

Optionen: `--size WxH` (Fenster, Standard 1280 × 800), `--fullscreen`, `--fps N` (Standard
60), `--device NAME` (ALSA-Gerät, Standard `default`), `--no-sound`, `--no-shm`, `--bench [S]`
(Benchmark mit S Sekunden pro Szene), `--seconds S` (nach S Sekunden beenden).

Tasten wie in den anderen Editionen: Esc oder Q beendet, Leertaste pausiert, S stoppt, links
und rechts wechseln die Position, hoch und runter (auch + und −) regeln die Lautstärke, V, 3,
P, R, L und B wie im Browser. F schaltet wie dort auf „nur Ansicht“ im Vollbild, F11 nur das
Fenster ins Vollbild. Mit der Maus gehen die Knöpfe und die Order-Liste, das Rad regelt die
Lautstärke.

## X11 von Hand

X11 ist ein Netzwerkprotokoll: Der Client schickt Anfragen über einen Socket, der Server
antwortet mit Antworten, Fehlern und Events zu je 32 Byte (Antworten auch länger). Für ein
Fenster mit Bildern braucht es nur einen kleinen Teil davon.

**Verbindung.** `DISPLAY=:0` heißt Unix-Socket `/tmp/.X11-unix/X0` (unter Linux zur Not
derselbe Name im abstrakten Namensraum), `DISPLAY=host:0` heißt TCP-Port 6000. Die erste
Nachricht wählt die Byte-Reihenfolge (hier `l`, little endian) und bringt das Cookie mit.
Das steht in `$XAUTHORITY` oder `~/.Xauthority`: Einträge aus Familie, Adresse,
Display-Nummer, Name (`MIT-MAGIC-COOKIE-1`) und Daten, jeweils mit einer Länge in Big Endian
davor. Das Programm nimmt den Eintrag für diesen Rechner und dieses Display, einen für jedes
Display, oder sonst ein passendes Cookie. Unter GNOME mit XWayland zeigt `XAUTHORITY` auf die
Datei, die Mutter anlegt.

**Beschreibung des Servers.** Die Antwort auf den Verbindungsaufbau liefert den Bereich der
Ids, die der Client vergeben darf, die größte erlaubte Anfrage, die Pixelformate und die
Bildschirme mit Wurzelfenster, Größe in Pixeln und Millimetern und ihren Visuals. Das
Programm verlangt 24 Bit Farbtiefe in 32 Bit pro Pixel mit Rot in Bit 16 bis 23, also BGRX
im Speicher. So arbeiten praktisch alle heutigen Server, auch XWayland und Xvfb.

**Fenster.** `CreateWindow` mit schwarzem Hintergrund und den Events für Tasten,
Maustasten, Freilegen (`Expose`) und Größe (`ConfigureNotify`). `ChangeProperty` setzt den
Titel (`WM_NAME`, `_NET_WM_NAME`), `WM_CLASS` und `WM_PROTOCOLS` mit `WM_DELETE_WINDOW`: Dann
schließt der Fenstermanager das Fenster nicht selbst, sondern schickt eine `ClientMessage`,
und das Programm beendet sich sauber. Dazu kommen `CreateGC` und `MapWindow`. Vollbild ist
eine Bitte an den Fenstermanager: eine `ClientMessage` `_NET_WM_STATE` mit
`_NET_WM_STATE_FULLSCREEN`, per `SendEvent` an das Wurzelfenster.

**Bilder.** Der Renderer liefert RGBA (Rot im niedrigsten Byte), das Fenster will BGRX: Beim
Kopieren werden Rot und Blau getauscht. Über die Erweiterung MIT-SHM teilen sich Programm und
Server ein Stück Speicher (`shmget`, `shmat`, dann `ShmAttach` beim Server). `ShmPutImage`
zeigt daraus einen Ausschnitt, ohne dass die Pixel durch den Socket müssen. Danach wartet das
Programm mit einer Rundreise (`GetInputFocus`) darauf, dass der Server fertig gelesen hat,
bevor das nächste Bild in denselben Speicher kommt. Ohne MIT-SHM (Server auf einem anderen
Rechner, oder `--no-shm`) gehen die Pixel mit `PutImage` durch den Socket, in Streifen, weil
eine Anfrage ohne die Erweiterung BIG-REQUESTS höchstens 256 KB groß sein darf. Ein Bild in
Full HD sind 32 solcher Anfragen zu je 34 Zeilen.

Gezeigt wird nur, was sich geändert hat: Der Renderer meldet nach jedem Bild bis zu vier
Rechtecke (`vis_dirty_rect`), die Ansicht immer, Leiste und Tafel nur bei Änderungen. Nach
einer neuen Fenstergröße oder einem `Expose` geht das ganze Bild hinaus.

**Tastatur.** Events nennen Tastencodes, keine Zeichen. `GetKeyboardMapping` liefert für
jeden Code die Keysyms (ohne und mit Umschalt), und das Programm nimmt das passende. Anders als
unter UEFI stimmt die Belegung damit, auch die deutsche. Bei einem `MappingNotify` (die
Belegung wurde gewechselt) liest es sie neu.

**Lesen ohne Warten.** Die Hauptschleife fragt Events ab, ohne zu blockieren, mit `recv` und
`MSG_DONTWAIT`. Den Socket selbst auf nicht blockierend zu stellen ginge schief: Dann bricht
das Schreiben einer großen `PutImage`-Anfrage mitten ab, sobald der Puffer des Sockets voll
ist.

## Ton über ALSA

`dlopen("libasound.so.2")` holt die Bibliothek, `dlsym` die Funktionen. Gebraucht werden nur
wenige: `snd_pcm_open` für das Gerät `default`, `snd_pcm_set_params` für 16 Bit Stereo mit
44 100 Hz und 100 ms Puffer (ALSA darf umrechnen, wenn die Karte die Rate nicht kann),
`snd_pcm_avail_update`, `snd_pcm_writei`, `snd_pcm_delay` und `snd_pcm_recover` nach einem
Unterlauf. Auf heutigen Desktops steckt hinter `default` das ALSA-Plugin von PipeWire oder
PulseAudio, sodass der Rustracker neben anderen Programmen spielt.

Eine Falle: Nach `snd_pcm_set_params` startet das Gerät erst, wenn sein Puffer voll ist.
Schreibt man nur ganze Blöcke von 1024 Frames, kann der Puffer knapp unter voll stehen
bleiben (bei 100 ms sind es 4410 Frames, vier Blöcke sind 4096), und das Gerät startet nie.
Das Programm schreibt deshalb immer so viel, wie hineinpasst, auch einen Teil eines Blocks,
und den Rest beim nächsten Mal.

## Die Hauptschleife

Ein Durchlauf macht drei Dinge:

1. **Ton.** Solange ALSA Platz hat, mischt das Programm den nächsten Block (`mp_render`,
   1024 Frames, Gleitkomma wie im Browser), legt Kanäle, Mix und Spektrum (`mp_spectrum`) in
   den nächsten Slot des Renderers und übergibt ihn mit `vis_commit` und der Zeit, zu der er zu
   hören sein wird: jetzt plus das, was ALSA noch vor sich hat (`snd_pcm_delay`). Die
   Lautstärke wirkt erst beim Umrechnen in 16 Bit, das Oszilloskop zeigt also immer das volle
   Signal. Ohne ALSA mischt das Programm 100 ms vor der Uhr her.
2. **Events.** Tasten gehen als Zeichen an `vis_key`, Klicks an `vis_pointer`, beide liefern
   eine Aktion zurück (Pause, Stopp, Position, Schleife, Vollbild, Benchmark), die das
   Programm ausführt wie die Seite im Browser.
3. **Bild.** Etwa 60-mal pro Sekunde `vis_frame` und die geänderten Teile ins Fenster. Während
   des Benchmarks so schnell wie möglich; die Zeit für Zeichnen und Zeigen geht als Kosten
   (`vis_bench_cost`) in die Spalte MS ein. Die Tabelle steht am Ende im Fenster und im
   Terminal.

Dazwischen wartet das Programm mit `poll` auf dem Socket bis zum nächsten Bild, höchstens 5 ms,
damit der Ton rechtzeitig nachgefüllt wird.

**Größe und Schrift.** Das Bild hat die Größe des Fensters, außer es passt nicht in den
Renderer (mehr als 1920 × 1200 Pixel oder breiter als 1920): Dann rechnet es in der Hälfte,
einem Drittel … und vergrößert, mit schwarzem Rand, wenn es nicht aufgeht. Die Schrift richtet
sich nach der Auflösung, die der Server meldet (Breite in Pixeln durch Breite in
Millimetern): so groß wie im Browser bei 100 % auf einem Bildschirm mit 96 dpi.

## Testen

Einen Desktop gibt es in der CI nicht, wohl aber Xvfb, einen X-Server ohne Bildschirm, der
seinen Bildspeicher in eine Datei schreibt (`-fbdir`). `linux/test.sh` baut das Programm und
`linux/fake_asound.c` als `libasound.so.2`, ein falsches ALSA: Es spielt in Echtzeit aus einem
Puffer von der Größe der verlangten Latenz, startet wie ALSA erst, wenn er voll ist, zählt
Unterläufe und schreibt alles in eine WAV-Datei. `LD_LIBRARY_PATH` sorgt dafür, dass `dlopen`
es statt des echten findet.

`linux/x11_test.py` legt eine Xauthority-Datei mit einem zufälligen Cookie an, startet Xvfb
damit und spricht selbst ein wenig X11, ebenfalls ohne Bibliothek, um dem Fenster des Programms
Events zu schicken (`SendEvent` mit leerer Maske geht an den Client, dem das Fenster gehört):

* **Ton, Maus, Taste, Schließen.** Zwei Schritte am Rad, ein Klick auf den Pausenknopf, die
  Leertaste, dann die Bitte des Fenstermanagers, das Fenster zu schließen. Geprüft werden die
  Meldungen (MIT-SHM, ALSA, Lautstärke 14 von 16, ein Klick, kein Unterlauf, sauberes Ende),
  der Ton über die Zeit (laut, still während der Pause, wieder laut) und das Bild im
  Bildspeicher von Xvfb.
* **Ohne Ton, `PutImage`, 2560 × 1600.** Das Bild wird in 1280 × 800 gerechnet und doppelt
  vergrößert; jedes Pixel muss ein Quadrat aus 2 × 2 sein, und ein Klick muss im vergrößerten
  Bild landen.
* **Benchmark** mit einer Sekunde pro Szene: Die Tabelle muss im Terminal stehen.
* **Fehler:** ohne X-Server und mit falschem Cookie muss das Programm sagen, woran es liegt.

## Grenzen

* Nur X11. Auf einem Wayland-Desktop läuft das Programm über XWayland; dort skaliert der
  Compositor das Fenster unter Umständen (bei Skalierung über 100 %), und das Bild wird
  unschärfer.
* Kein Warten auf den Bildwechsel des Monitors: X11 selbst kennt keinen, dafür bräuchte es die
  Erweiterung Present. Bei schnellen Ansichten kann das Bild reißen.
* Ein Thread für alles. Ein Bild, das länger dauert als der Tonpuffer (100 ms), führt zu einem
  Aussetzer; die Ansichten brauchen auf heutigen Rechnern weit weniger.
* Kein Dateidialog: Der Knopf FILE tut nichts, der Song kommt von der Kommandozeile.
* Nur 24 Bit Farbtiefe in 32 Bit pro Pixel, keine Server mit Palette oder 16 Bit.
