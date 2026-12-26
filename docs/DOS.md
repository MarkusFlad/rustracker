# Die DOS-Edition des Rustrackers

Dieses Dokument beschreibt, wie der Rustracker auf einem PC unter DOS läuft: welche Teile in
Assembler geschrieben sind und warum, welche in Rust, wie das Programm geladen und gestartet
wird und welchen Weg Bild und Ton von Rust bis zur VGA-Karte und zum Sound Blaster nehmen.

Ziel war ein Pentium (gedacht ist ein Pentium 133) mit VGA (Modus 13h, 320 × 200 Pixel, 256
Farben) und Sound Blaster 16 oder 2.0/Pro, unter DOS ohne Speichermanager. In DOSBox läuft das
Programm genauso. Auf PCs, die kein DOS mehr starten, läuft dasselbe Programm als UEFI-Anwendung; wie, beschreibt
[UEFI.md](UEFI.md).

## Überblick

| Datei | Sprache | Aufgabe |
|---|---|---|
| `dos/stub.asm` | Assembler, 16 Bit | `RTRACK.COM`: der Lader. Läuft im Real Mode unter DOS, lädt alles, schaltet in den Protected Mode und wieder zurück |
| `dos/entry.asm` | Assembler, 32 Bit | Einstieg in `RTRACK.BIN`: Segmente, Interrupt-Tabelle, Interrupt-Controller, Interrupt-Einsprung, Port-Zugriffe |
| `dos/rt.asm` | Assembler, 32 Bit | `memcpy`, `memset`, `memmove`, `memcmp`, die der Compiler aufruft, und zwei Hilfen für Speicherzugriffe, die der Compiler nicht wegoptimieren darf |
| `dos/dos.rs` | Rust | die DOS-Schicht: Sound Blaster, DMA, Interrupt-Logik, Tastatur, Palette, VGA-Ausgabe, Kommandozeile, Meldungen |
| `dos/play.rs` | Rust | gemeinsam mit der UEFI-Edition: Mischen Block für Block, Renderer-Slots, Uhr der Anzeige, Tasten, Hauptschleife, Benchmark-Details |
| `dos/hda.rs` | Rust | gemeinsam mit der UEFI-Edition: Intel HD Audio (Controller, Befehlsringe, Ausgabestrom); die Codec-Seite steht in `src/hda_codec.rs` |
| `dos/rtrack.rs` | Rust | Wurzel des Crates: bindet die Quellen aus `src/` ein und übersetzt sie mit `--cfg dos` |
| `src/*.rs` | Rust | Replayer, FFT, Framebuffer-Renderer mit allen Ansichten: dieselben Dateien wie im Browser |
| `dos/link.ld` | Linker-Skript | legt alles als flaches Abbild ab Adresse 0 ab |
| `dos/selftest.asm` | Assembler, 32 Bit | Testrahmen für Linux: lässt den Rust-Teil ohne Hardware laufen |
| `dos/build.sh`, `dos/package.sh` | Shell | bauen und packen |

Von rund 4 400 Zeilen in `dos/` sind etwa 1 250 Assembler (davon gut 700 der Lader) und
etwa 3 150 Rust, davon gut 1 300 (`play.rs`, `hda.rs`) gemeinsam mit der UEFI-Edition. Der
weitaus größte Teil des Programms, Replayer und Renderer, kommt unverändert aus `src/`.

## Warum eine .COM- und eine .BIN-Datei?

Das Programm braucht im Betrieb gut 9 MB Speicher: Der Renderer hält Puffer für Mandelbrot,
Voxel-Landschaft, See, Spektrogramm und das Bild selbst. Unter DOS stehen einem Programm aber
nur die unteren 640 KB direkt zur Verfügung, und im Real Mode sieht der Prozessor ohnehin nur
das erste Megabyte, in Stücken von 64 KB. Der Rest des Speichers, der Erweiterungsspeicher
oberhalb von 1 MB, ist nur im 32-Bit-Protected-Mode bequem nutzbar.

Üblich war dafür ein DOS-Extender: eine `.EXE` im LE- oder LX-Format mit einem Stub wie
DOS/4GW, gebaut mit Watcom C oder DJGPP. Für Rust gibt es keine solche Toolchain und kein
DOS-Target. Deshalb besteht der Rustracker aus zwei Teilen:

* **`RTRACK.COM`** ist der Lader, gut 2 KB groß. Das COM-Format ist das einfachste Programmformat
  von DOS: Die Datei wird ohne Kopf und ohne Relokation an Offset 100h eines Segments geladen und
  dort gestartet. Code und Daten müssen in 64 KB passen, was für den Lader reicht. Er ist in
  16-Bit-Assembler geschrieben, weil er DOS- und BIOS-Funktionen über Software-Interrupts
  aufruft (`int 21h`, `int 10h`, `int 15h`, `int 2Fh`), und das geht nur im Real Mode. Eine
  `.EXE` im MZ-Format hätte keinen Vorteil gebracht, nur einen Kopf mit Relokationstabelle, den
  der Lader nicht braucht.
* **`RTRACK.BIN`** ist das eigentliche Programm: ein flaches 32-Bit-Abbild ohne jedes
  Dateiformat, etwa 200 KB groß. Der Linker legt Code und Daten ab Adresse 0 ab; der Lader
  kopiert die Datei in den Erweiterungsspeicher und stellt die Segmente so ein, dass ihre Basis
  die Ladeadresse ist. Dann stimmen alle absoluten Adressen im Code, ohne dass etwas relokiert
  werden muss. Am Anfang der Datei steht ein kleiner Kopf (`RTRK`, Speicherbedarf, Dateigröße),
  den der Lader prüft.

Die beiden Teile könnte man auch zu einer Datei zusammenfügen (der Lader liest sich dann selbst
ab einem festen Offset). Getrennt sind sie leichter zu bauen und zu prüfen.

Einen DOS-Extender braucht der Rustracker nicht, weil er sich selbst in den Protected Mode
schaltet und dort bleibt, bis er beendet wird. Er ruft dazwischen weder DOS noch das BIOS auf.
Der Preis: Er läuft nur, wenn DOS im Real Mode läuft. EMM386, QEMM oder eine Windows-DOS-Box
versetzen den Prozessor in den Virtual-8086-Modus, aus dem man so nicht in den Protected Mode
kommt (dafür gäbe es die Schnittstellen VCPI und DPMI). Der Lader prüft das und bricht mit einer
Meldung ab. HIMEM.SYS stört nicht, im Gegenteil: Den Erweiterungsspeicher holt sich der Lader
darüber.

## Was in Assembler ist und warum

Assembler steckt nur dort, wo Rust nicht hinkommt.

**Der Lader (`stub.asm`, 16 Bit, Real Mode).** Rust kann keinen 16-Bit-Real-Mode-Code erzeugen,
und die Arbeit des Laders besteht fast nur aus Aufrufen von DOS und BIOS:

* Speicher ordnen (`int 21h`, 4Ah und 48h), Dateien öffnen und lesen (3Dh, 3Fh, 42h),
* Erweiterungsspeicher von HIMEM.SYS holen (XMS über `int 2Fh` 4310h, dann Funktionen 09h
  allozieren, 0Ch sperren und physische Adresse erfahren, 0Bh kopieren), ersatzweise über das
  BIOS (`int 15h` 88h und 87h),
* den Bildschirm in Modus 13h schalten (`int 10h`),
* die Umschaltung in den Protected Mode: Deskriptortabelle (GDT) laden, Bit PE im Register CR0
  setzen, weiter mit einem Fernsprung in ein 32-Bit-Codesegment,
* den Rückweg: 16-Bit-Segmente laden, PE löschen, Fernsprung in den Real Mode, die
  Interrupt-Tabelle des Real Mode und die Interrupt-Controller wiederherstellen.

**Der 32-Bit-Einstieg (`entry.asm`).** Der Code läuft im Protected Mode, aber manches kann Rust
hier nicht:

* Segmentregister laden und den Stapel einrichten, bevor irgendein Rust-Code läuft.
* Die Interrupt-Tabelle (IDT) aufbauen und mit `lidt` laden.
* Die Einsprungpunkte der Interrupts schreiben. Ein Interrupt-Handler muss alle Register retten,
  den FPU-Zustand sichern (`fsave`, `frstor`) und mit `iretd` zurückkehren statt mit `ret`.
  Rust kennt dafür nur die instabile Aufrufkonvention `x86-interrupt`, und die passt nicht zum
  Sprachkern-Subset, auf das sich das ganze Projekt beschränkt.
* Die Ports der Hardware ansprechen: `in` und `out`. In Rust ginge das mit Inline-Assembler
  (`asm!`), aber der gehört zur Bibliothek `core`, die das Projekt bewusst nicht benutzt (siehe
  unten). Also gibt es winzige Funktionen `inb`, `outb`, `irq_enable` (`sti`) und `irq_disable`
  (`cli`), die Rust wie normale C-Funktionen aufruft.
* Die Interrupt-Controller (zwei 8259) von den Vektoren 08h/70h auf 20h–2Fh umlegen, damit
  Hardware-Interrupts nicht mit den Prozessor-Ausnahmen 0–31 zusammenfallen.
* Prozessor-Ausnahmen abfangen: Bei einem Fehler kehrt das Programm zum Lader zurück, der Nummer,
  Adresse (EIP) und Fehlercode anzeigt, statt den Rechner hängen zu lassen.
* Den Wachhund ausführen: Meldet `rust_irq`, dass die Hauptschleife 30 Sekunden lang kein Bild
  fertig bekommen hat, kehrt der Einstieg direkt aus dem Interrupt zum Lader zurück. Der zeigt
  die Adresse, an der die Hauptschleife gerade war; mit der Linker-Map (`rtrack.map`) lässt
  sie sich einer Funktion zuordnen.

**Die Laufzeit (`rt.asm`).** Der Compiler erzeugt für Kopierschleifen und große Zuweisungen
Aufrufe von `memcpy` und `memset`. Normalerweise kommen die aus der C-Bibliothek oder aus
`compiler_builtins`; hier gibt es beides nicht, also stehen sie in ein paar Zeilen Assembler
(`rep movsd`, `rep stosb`). Dazu kommen `peek32` und `poke32`: Lese- und Schreibzugriffe auf
Variablen, die der Interrupt-Handler und das Hauptprogramm teilen, und die der Optimierer nicht
in Register verlegen darf.

## Was in Rust ist

**Gemeinsam mit dem Browser.** Replayer (`replayer.rs`), FFT (`fft.rs`), Spektrum und der
komplette Framebuffer-Renderer mit allen Ansichten, Knopfleiste und Pattern-Tabelle (`vis*.rs`,
`gfx.rs`, `voxel_space.rs` …) sind dieselben Quellen wie in der WebAssembly-Fassung.
`dos/rtrack.rs` bindet sie mit `#[path = "../src/..."]` ein. Das funktioniert, weil das Projekt
nur den Sprachkern von Rust benutzt: keine Standardbibliothek, nicht einmal `core`, sondern eine
eigene Minimalfassung der Sprachelemente (`preview/minicore_lang.rs`). Ob ein Prozessor Pentium
oder WebAssembly heißt, ist diesem Code egal.

Für DOS gibt es mit `--cfg dos` nur wenige Abweichungen in `src/`:

* kleinere Puffer (Framebuffer für 320 × 200 statt 1,1 Millionen Pixel, Platz für Songs bis 4 MB),
* Linien in 16.16-Festkomma statt in Gleitkomma (`gfx.rs`): Jede Umwandlung von Gleitkomma in
  eine ganze Zahl kostet auf der x87-FPU des Pentium viele Takte, weil dafür der Rundungsmodus
  umgeschaltet wird,
* höchstens ein Kurvenpunkt pro Pixelspalte im Oszilloskop (`vis_osc.rs`),
* die Linien des 3D-Spektrums ebenfalls in Festkomma (`vis_spec.rs`),
* Würfelflächen mit 128 × 128 statt 256 × 256 Pixeln und eine Mandelbrot-Fläche in halber
  Auflösung mit kleinerem Rechenanteil pro Bild (`vis.rs`, `vis_cube.rs`, `vis_mandel.rs`),
* ein Mischer in Festkomma (`Player::render_int` in `replayer.rs`, `mp_render_int` in
  `api.rs`): Position als ganze Zahl plus 32-Bit-Bruchteil, Lautstärke in 1/32768, Panorama in
  1/4096, Summe in 32 Bit. Er macht dieselben Schritte wie der Gleitkomma-Mischer des Browsers
  (lineare Interpolation, Lautstärkerampe, Loops); nur zwischen den Aufrufen bleibt der
  Kanalzustand in Gleitkomma, damit die Effekte des Replayers unverändert bleiben. Der
  Testrahmen vergleicht beide (Ansicht 10): Der Abstand liegt bei über 50 dB unter dem Signal,
  also unter dem Rauschen der 8-Bit-Samples selbst.

**Gemeinsam mit der UEFI-Edition (`dos/play.rs`).** Was nicht an DOS hängt, steht in einem
eigenen Modul, das auch die UEFI-Edition benutzt: Mischen eines Blocks in den Ausgabepuffer
(`fill_block`), Abholen eines Blocks für den Renderer, die Uhr der Anzeige aus Blockzahl und
Position, die Tasten, die Hauptschleife und die Benchmark-Details. Es ist ein Untermodul von
`dos/dos.rs` und ruft für alles, was an der Hardware hängt, Funktionen der DOS-Schicht auf
(`next_key`, `present`, `block_position` …); die Liste steht in [UEFI.md](UEFI.md#was-dos-und-uefi-teilen).

**Speziell für DOS (`dos/dos.rs`).**

* `rust_main`: Ablaufsteuerung von der Boot-Information bis zum Ende.
* Kommandozeile (`/M`, `/W`, `/V`, `/?`) und Umgebungsvariablen (`BLASTER`, `RTRACK`).
* Sound Blaster: DSP zurücksetzen, Version lesen, DMA-Controller und DSP programmieren, im
  Interrupt nachmischen, am Ende anhalten.
* Tastatur: direkt am Tastatur-Controller abgefragt.
* Bild: Palette, die dem Bild folgt, Umrechnung in Palettenindizes, Ausgabe im Strahlrücklauf.
* Meldungen: ein Text-Puffer im konventionellen Speicher, den der Lader nach dem Zurückschalten
  ausgibt.
* `rust_selftest`: derselbe Ablauf ohne Hardware für den Linux-Testrahmen.

Übersetzt wird mit dem normalen `rustc` für das Target `i586-unknown-linux-gnu` (32 Bit,
Pentium-Befehlssatz ohne MMX und SSE, Gleitkomma auf der x87-FPU) als reine Objektdatei. Linux
spielt dabei keine Rolle; es wird keine einzige Linux-Funktion aufgerufen. `nasm` übersetzt die
Assembler-Teile, `ld.lld` verbindet alles nach `dos/link.ld` zu einem flachen Abbild.

## Wie das Programm startet

```
DOS  ──>  RTRACK.COM (Real Mode, 16 Bit)
            1. Speicher an DOS zurückgeben, V86-Modus ausschließen
            2. RTRACK.BIN und den Song öffnen, Kopf prüfen
            3. ~10 MB Erweiterungsspeicher holen (XMS oder BIOS), A20-Leitung an
            4. RTRACK.BIN und Song dorthin kopieren (in 32-KB-Stücken)
            5. 32 KB konventionellen Speicher für den DMA-Puffer holen
            6. Boot-Information füllen, VGA-Modus 13h einschalten
            7. GDT laden, CR0.PE setzen, Fernsprung ──┐
                                                       v
          RTRACK.BIN (Protected Mode, 32 Bit)   entry.asm: Segmente, Stapel, BSS löschen,
                                                IDT, Interrupt-Controller auf 20h–2Fh
                                                       v
                                                rust_main (dos.rs): Optionen, Sound Blaster
                                                finden, Song laden, Wiedergabe starten,
                                                Hauptschleife bis Esc, Sound Blaster anhalten
                                                       v
          RTRACK.COM  <──  Fernsprung zurück, Real Mode, Interrupt-Controller und
                           Textmodus wiederherstellen, Meldungen ausgeben,
                           Speicher freigeben, Ende mit Rückgabewert
```

Die **Boot-Information** ist eine kleine Struktur im Lader, deren physische Adresse
`RTRACK.BIN` beim Start in einem Register bekommt: Ladeadresse, Speichergröße, Adresse und
Länge des Songs, Adresse des DMA-Puffers, Adressen der Werte von `BLASTER` und `RTRACK`, der
Meldungspuffer, die Kommandozeile, zwei Felder, in die der Einstieg bei einer
Prozessor-Ausnahme Adresse und Fehlercode schreibt, und zwei Felder, in die das Programm nach
einem Benchmark Lage und Länge der Ergebnistabelle im Meldungspuffer schreibt. Der Lader
schreibt diesen Teil nach dem Zurückschalten zusätzlich in die Datei `BENCH.TXT`.

## Speicher und Adressen

```
physisch
00000000  Interrupt-Tabelle des Real Mode, BIOS-Daten, DOS
          RTRACK.COM (Code, Daten, Meldungspuffer, 32-KB-Lesepuffer)
          DMA-Puffer (32 KB, davon 8 KB benutzt)
000A0000  VGA-Grafikspeicher (Modus 13h: 64 000 Bytes, ein Byte pro Pixel; /X: vier Ebenen)
00100000  HMA (bleibt frei)
00110000  RTRACK.BIN, falls kein XMS (mit XMS: wo HIMEM.SYS den Block hinlegt)
            Code (~190 KB), Konstanten, Daten
            BSS (~8,9 MB): Zustand des Renderers mit Framebuffer, Mandelbrot- und
            Voxelpuffern, Paletten-Tabellen, Kanalpuffer, FFT
            Stapel (256 KB)
          Song (aufgerundet auf 4 KB)
```

Code- und Datensegment von `RTRACK.BIN` haben die Ladeadresse als Basis und eine Grenze von
4 GB. Eine physische Adresse `p` erreicht Rust deshalb über den Zeiger `p − Basis`: Für Adressen
unterhalb des Programms (VGA-Speicher, DMA-Puffer, Boot-Information) ist das eine riesige Zahl,
aber die Adressrechnung des Prozessors läuft modulo 2³² und landet genau bei `p`. So braucht
das Programm keine weiteren Segmente.

## Der Weg des Bildes: vom Rust-Array in den VGA-Speicher

1. **Rendern.** Die Hauptschleife ruft `vis_frame(now, 320, 200)`. Der Renderer zeichnet in
   sein Array `fb: [u32; FB_PIXELS]`, ein Feld im großen statischen Zustand `VIS` (also in der
   BSS des Abbilds): 320 × 200 Pixel im Format RGBA, je 32 Bit. Das ist exakt derselbe Code wie
   im Browser, wo dieses Array über JavaScript in ein Canvas kopiert wird. Zurück kommt ein
   Zeiger auf das Array. Jedes Bild neu gezeichnet wird nur die Ansicht. Knopfleiste und
   Seitenleiste zeichnet der Renderer nur, wenn sich ihr Inhalt geändert hat; die Statuszeile
   und die Pattern-Zeilen also bei jeder neuen Zeile, Titel und Order-Liste nur bei einer neuen
   Position. Sonst bleiben die Pixel vom letzten Bild im Array stehen. Welche Bereiche sich
   geändert haben (die Ansicht und bis zu drei weitere), meldet er über `vis_dirty_count` und
   `vis_dirty_rect`.
2. **Palette wählen** (`update_palette`, alle vier Bilder). VGA zeigt in Modus 13h 256 Farben
   gleichzeitig, jede frei wählbar aus 262 144 (6 Bit pro Grundfarbe). Das Programm zählt, wie
   oft jede Farbe im Bild vorkommt, gerundet auf 5 Bit pro Grundfarbe (32 768 mögliche Farben).
   Die 255 häufigsten bekommen einen Palettenplatz (Platz 255 dient als Markierung, siehe
   unten). Das geschieht alle acht Bilder. Farben, die schon einen Platz haben, behalten
   ihn; nur neue Farben ändern Einträge. So verschieben sich die Farben bereits angezeigter
   Pixel nicht.
3. **Umrechnen** (`convert_changed`). Jedes RGBA-Pixel der geänderten Bereiche wird zu einem
   Byte, dem Palettenindex, im Array `BACK: [u8; 64000]`; die übrigen Bytes stimmen noch vom
   letzten Bild. Nach einer Änderung der Palette rechnet das Programm das ganze Bild um, weil
   dann jeder Index anders sein kann. Der Testrahmen kann bei jedem Bild prüfen, dass das
   Ergebnis genau dem einer vollständigen Umrechnung entspricht (Ansicht + 32768); die CI tut
   das. Farben mit eigenem Platz bekommen ihn direkt; die übrigen den
   Platz mit der nächstliegenden Farbe. Das Ergebnis wird je Farbe in einer Tabelle mit einem
   Byte pro Farbe zwischengespeichert (32 KB, klein genug für den Cache des Pentium; 255 heißt
   „noch nicht gesucht“), bis sich die Palette ändert. Hat ein Pixel dieselbe Farbe wie sein
   linker Nachbar, was in Flächen, Schrift und verdoppelten Pixeln oft vorkommt, wird der Index
   einfach wiederholt. Dithering gibt es nicht mehr: Bei 256 passend gewählten Farben
   sind Verläufe sauber genug.
4. **Auf den Strahlrücklauf warten** (`wait_retrace`). Das Programm fragt Port 3DAh ab, bis der
   Elektronenstrahl unten angekommen ist und zurück nach oben läuft (Bit 3). In dieser Zeit ist
   ein Wechsel unsichtbar.
5. **Palette schreiben** (`write_dac`). Nur die geänderten Einträge: Index an Port 3C8h, dann
   Rot, Grün, Blau (je 6 Bit) an Port 3C9h.
6. **Kopieren** (`show_changed`). Die Bytes der geänderten Bereiche aus `BACK` gehen in
   Zugriffen zu je 32 Bit an die physische Adresse A0000h, nach einer Palettenänderung alle
   64 000. In Modus 13h ist der Grafikspeicher linear: Pixel (x, y) liegt bei
   A0000h + 320·y + x. Die Karte zeigt das ab dem nächsten Bildaufbau an.

Modus 13h hat nur eine Bildseite. Das Kopieren dauert länger als der Strahlrücklauf, deshalb
könnte im unteren Bildteil kurz eine Kante zu sehen sein (auf dem Pentium 133 war keine zu
sehen), und jedes Bild dauert eine ganze Zahl von Bildschirmdurchläufen (1/70 s).

**Mode X (Option `/X`).** Mit `/X` schaltet das Programm die VGA zu Beginn in den unverketteten
256-Farben-Modus, den „Mode X“ der Demo- und Spieleprogrammierer (hier mit 200 statt 240
Zeilen): Drei Register (Sequencer 4, CRTC 14h und 17h) machen aus den 256 KB Videospeicher vier
Ebenen zu je 64 KB. Pixel (x, y) liegt in Ebene x mod 4 an Stelle 80·y + x/4; welche Ebene ein
Schreibzugriff trifft, wählt das Map-Mask-Register (Sequencer 2). Eine Seite braucht 16 000
Bytes je Ebene, es passen also vier hinein; das Programm nutzt drei, bei 0, 16 KB und 32 KB.
`show_page` schreibt das neue Bild in eine Seite, die gerade nicht zu sehen ist, und setzt dann
die Startadresse der Anzeige (CRTC 0Ch/0Dh) auf diese Seite. Die Karte übernimmt sie beim
nächsten Strahlrücklauf: kein Warten, kein Zerreißen. Weil sich nur das obere Byte der
Startadresse ändert, kann die Karte keine halb geschriebene Adresse erwischen. Die Seite, in
die geschrieben wird, war drei Bilder vorher zu sehen; ist ein Rechner schneller als die 70 Hz
des Bildschirms, wartet das Programm, bis sie sicher nicht mehr angezeigt wird. Eine geänderte
Palette wird im Strahlrücklauf geschrieben, in dem die neue Seite erscheint.

`BACK` bleibt dabei in Bildschirmreihenfolge; beim Kopieren fasst `gather_plane` je vier
Pixel einer Ebene, die in `BACK` vier Bytes auseinanderliegen, zu einem 32-Bit-Zugriff
zusammen. Ein erster Versuch hat `BACK` schon bei der Umrechnung nach Ebenen sortiert. Das
verdoppelte auf dem Pentium 133 die Zeit der Umrechnung: Die Pixel gingen abwechselnd in vier
Bereiche 16 KB auseinander, und der Daten-Cache des Pentium nimmt geschriebene Daten, die er
noch nicht hat, nicht auf.

Gelohnt hat sich der Mode X auf dem Pentium 133 kaum: Jede Seite braucht das ganze Bild, und
das Kopieren in die Ebenen kostete dort gut 5 ms statt rund 1 ms für die geänderten Bereiche in
Modus 13h. Das fraß den Gewinn durch das Nicht-Warten fast ganz auf (siehe Testen). Deshalb
bleibt Modus 13h der Standard und der Mode X eine Option.

## Der Weg des Klangs: vom Mischer über DMA zum Sound Blaster

Der Sound Blaster holt sich die Klangdaten selbst aus dem Speicher, über den DMA-Controller des
PC (zwei 8237-Bausteine). Der Prozessor muss nur dafür sorgen, dass rechtzeitig neue Daten
bereitliegen.

```
mp_render_int (Replayer, Rust)   DMA-Puffer im konventionellen Speicher
  1024 Stereo-Frames i32  ──>   ┌──────────────┬──────────────┐
  auf i16 begrenzt               │  Hälfte 0    │  Hälfte 1    │  je 1024 Frames
  (im Interrupt)                 └──────────────┴──────────────┘
                                   ^ DMA-Controller liest im Kreis (Auto-Init)
                                   v
                                 Sound Blaster (DSP) ──> Lautsprecher
                                   │ nach jeder Hälfte: Interrupt (IRQ 5)
                                   v
                                 rust_irq: Hälfte, die gerade fertig wurde, neu füllen
```

* **Der Puffer** liegt im konventionellen Speicher, weil der DMA-Controller des ISA-Busses nur
  die ersten 16 MB physischen Speichers erreicht und ein Transfer keine 64-KB-Grenze
  (16-Bit-DMA: 128-KB-Grenze) überschreiten darf. Der Lader holt dafür 32 KB von DOS, `dos.rs`
  sucht darin eine passende Lage für 8 KB.
* **Die Einstellungen der Karte** (Port, IRQ, DMA-Kanäle) stehen in der Umgebungsvariablen
  `BLASTER`, die die Installation der Karte in die AUTOEXEC.BAT schreibt, z. B.
  `A220 I5 D1 H5 T6`. Fehlt sie, gelten diese Werte. Beim Sound Blaster 16 liest das Programm
  IRQ und DMA außerdem direkt aus den Mixer-Registern 80h und 81h der Karte und nimmt diese
  Werte, wenn sie von `BLASTER` abweichen; es meldet das beim Beenden. Ist kein 16-Bit-DMA-Kanal
  eingestellt, spielt es wie ein Sound Blaster Pro mit 8 Bit.
* **Sound Blaster 16** (DSP-Version 4 oder höher): 22,05 kHz, mit `/H` 44,1 kHz, 16 Bit,
  Stereo über den 16-Bit-DMA-Kanal (meist 5). Bis zur Messung auf dem Pentium 133 waren
  44,1 kHz Standard; dort brauchte das Mischen aber über 40 % der Rechenzeit (siehe Testen). Bei
  22 kHz ist es die Hälfte, und die Samples eines MOD-Moduls reichen selten über 16 kHz hinaus.
  Das Oszilloskop zeigt bei 22 kHz einen doppelt so langen Ausschnitt. Programmiert werden Adresse, Seite und Länge des ganzen Puffers im
  DMA-Controller (Ports C4h–D8h, Seitenregister 8Bh), Modus „Auto-Init, Lesen“; dann am DSP die
  Abtastrate (Befehl 41h) und die Wiedergabe mit Befehl B6h (16 Bit, Auto-Init, FIFO), Modus 30h
  (Stereo, vorzeichenbehaftet) und der Länge einer Hälfte. Nach jeder Hälfte meldet sich die
  Karte mit einem Interrupt, und der DMA-Controller liest ohne Pause in der anderen Hälfte weiter.
* **Sound Blaster 2.0/Pro**: 22 kHz, 8 Bit, Mono über den 8-Bit-DMA-Kanal (meist 1), mit
  Zeitkonstante (Befehl 40h), Blocklänge (48h) und Auto-Init-Wiedergabe (1Ch).
* **Der Interrupt.** Der Einstieg in `entry.asm` rettet die Register und den FPU-Zustand, denn
  das Hauptprogramm könnte gerade mitten in einer Gleitkomma-Rechnung des Renderers sein, und
  auch im Interrupt fällt etwas Gleitkomma an (Kanalsignale für die Anzeige, Zustand zwischen
  den Ticks). Dann ruft er `rust_irq` auf. Diese Funktion
  bestätigt den Interrupt am DSP (Lesen von Port 22Fh bzw. 22Eh), mischt mit `mp_render_int` die
  nächsten 1024 Frames in die Hälfte, die gerade abgespielt wurde, und schickt dem
  Interrupt-Controller das Ende des Interrupts (EOI). Weil die Musik so im Interrupt entsteht,
  läuft sie gleichmäßig weiter, egal wie lange ein Bild zum Rendern braucht.
* **Daten für die Anzeige.** Im selben Interrupt kopiert `capture` die Kanalsignale und das
  Summensignal des Blocks in einen Zwischenpuffer. Die Hauptschleife übernimmt sie in den
  Renderer, wie im Browser die Nachrichten des AudioWorklets. Das Spektrum berechnet sie nur für
  die Ansichten, die es zeigen (Spektrum, Würfel, See), und dort jedes zweite Mal; auf einem
  Pentium 133 kostet es spürbar Zeit. Bei 22 kHz reicht eine FFT über 2048 Werte: Sie umfasst
  dieselben 93 ms mit derselben Auflösung von 10,8 Hz wie 4096 Werte bei 44,1 kHz und kostet
  weniger als die Hälfte. Der Renderer erwartet die Werte einer 4096-Punkte-FFT, deshalb werden
  die 1025 Werte auf 2049 verteilt und dazwischen interpoliert.
* **Die Uhr der Anzeige.** Welcher Moment gerade zu hören ist, ergibt sich aus der Zahl der
  Interrupts (fertige Hälften) und dem Stand des DMA-Zählers. Danach richten sich Oszilloskop,
  Pattern-Zeile und alle Effekte.

Stimmen IRQ oder DMA-Kanal nicht, kommt nie ein Interrupt: Es entsteht kein Ton, und weil die
Uhr der Anzeige an den Interrupts hängt, steht auch das Bild still. Das Programm erkennt das
nach 100 Bildern ohne Interrupt (mindestens anderthalb Sekunden, weil jedes Bild auf einen
Strahlrücklauf wartet), beendet sich und erklärt, was zu prüfen ist. Plug-and-Play-Karten wie
der Sound Blaster 16 PnP sind unter reinem DOS erst nutzbar, wenn ihr Treiber (bei Creative
CTCM) sie eingerichtet hat; Windows 98 erledigt das, auch für den „MS-DOS-Modus“.

Beim Beenden hält das Programm die Wiedergabe an (DSP-Befehle D5h/D9h bzw. D0h/DAh), maskiert
den Interrupt, sperrt den DMA-Kanal und setzt den DSP zurück.

### Ohne Sound Blaster

Heutige PCs haben statt eines Sound Blasters Intel High Definition Audio (HD Audio). Findet das
Programm keinen Sound Blaster, sucht es einen HD-Audio-Controller und spielt darüber. Gibt es
keinen, der passt, oder bekommt es `/N`, spielt es ohne Ton.

#### Über HD Audio

Unter DOS gibt es für HD Audio keine Treiber, das Programm bringt deshalb einen eigenen kleinen
mit. Die Aufgabe teilt sich in zwei Teile:

* **Der Controller** (`dos/hda.rs`) ist ein PCI-Gerät. Das Programm sucht ihn über den
  PCI-Konfigurationsraum (Ports CF8h/CFCh, Klasse 0403h oder bei Intel 0401h, wenn der DSP des
  Controllers eingeschaltet ist), schaltet Speicherzugriff und Busmaster ein und findet seine
  Register in einem Speicherfenster unter 4 GB. Hat ein Controller keinen passenden Codec,
  versucht es den nächsten. Weil das
  Programm im Protected Mode ohne Paging läuft, liest und schreibt es sie direkt; ein
  Real-Mode-Programm bräuchte dafür Tricks. Nach einem Reset melden sich die Codecs in
  `STATESTS`. Befehle an einen Codec gehen über zwei Ringpuffer im Speicher: Der Controller
  holt sie per DMA aus dem CORB und schreibt die Antworten in den RIRB. Das Programm fragt
  dabei ab, statt auf Interrupts zu warten.
* **Der Codec** (`src/hda_codec.rs`) ist der Chip an den Buchsen, meist ein Realtek ALC. Er ist
  ein Graph aus nummerierten Knoten: Wandler (DACs), Mischer, Wahlschalter und die Anschlüsse
  selbst, jeder mit seinen Eigenschaften und der Liste der Knoten, von denen er sein Signal
  nehmen kann. Das Programm liest den ganzen Graphen aus und sucht die analogen Ausgänge: die
  vorderen Kanäle des Line-Out, Kopfhörer und Lautsprecher, keine digitalen und keine, die laut
  ihrer Konfiguration nicht angeschlossen sind. Von jedem sucht es in die Tiefe einen Weg zu
  einem analogen DAC. Auf diesem Weg werden die Anschlüsse auf Ausgang gestellt (Kopfhörer mit
  ihrem Verstärker), die Wahlschalter gesetzt, die benutzten Eingänge der Mischer eingeschaltet
  und die anderen stummgeschaltet, die Verstärker auf 0 dB gestellt und der DAC auf den
  Datenstrom 1 mit 44,1 kHz, 16 Bit, Stereo.

Der Datenstrom ist ein Puffer aus zwei Hälften wie beim Sound Blaster, beschrieben durch eine
Liste mit zwei Einträgen, die der Controller immer wieder per DMA liest. Seinen Interrupt
braucht das Programm nicht; das erspart die Suche, auf welchem Interrupt er unter DOS landet.
Stattdessen meldet sich der Timer 0 viermal pro Block (alle 5,8 ms), und `rust_irq` schaut nach,
ob der Controller die Hälfte verlassen hat, die er gerade spielte. Wenn ja, mischt es den
nächsten Block hinein. Die Position im Puffer ist auch die Uhr der Anzeige, so genau wie sonst
der DMA-Zähler des Sound Blasters. Sie steht im Register `LPIB` des Datenstroms und zusätzlich
im DMA-Positionspuffer, in den der Controller die Positionen aller Datenströme schreibt; das
Programm nimmt, was sich nach dem Start bewegt. Bewegt sich innerhalb von 100 ms keines von
beiden, schreibt es die wichtigsten Register des Controllers in die Meldungen und spielt ohne
Ton weiter. Die UEFI-Edition benutzt denselben Treiber, dort mit acht Blöcken statt zwei Hälften
und einem Timer-Event der Firmware statt Timer 0 ([UEFI.md](UEFI.md#der-weg-des-klangs)).

Die Lautstärke regelt der Verstärker auf dem Weg, der dem DAC am nächsten liegt; beim Realtek
ALC898 ist das der Mischer 0Ch mit 0,75 dB pro Stufe. Das Programm startet bei −12 dB, weil
Line-Outs bei 0 dB sehr laut sind. Beim Beenden hält es den Datenstrom an und setzt den
Controller zurück; bei einem Absturz tut das `rust_cleanup`, sonst würde der Controller seinen
Puffer endlos wiederholen.

Auf einem Haswell-PC mit einem HDMI-Controller (00:03.0) und dem Controller des Chipsatzes
(00:1B.0) mit Realtek ALC898 nimmt es Letzteren; den HDMI-Controller fragt es nur als letzten
Versuch, weil er auf diesen Systemen den Grafiktreiber braucht. Die Meldungen nennen Controller,
Codec und die Wege, etwa:

```
HD Audio at 00:1B.0 (8086:8C20): codecs 0004, codec 2 (10EC:0899), 44100 Hz, 14<0C<02 1B<0C<02
```

Ein Test prüft die Suche gegen den Inhalt von `/proc/asound/card*/codec#*` dieses Rechners
(`tests/data/hda-codecs-haswell.txt`): Er spielt den Codec nach, Befehl für Befehl. Der Weg
führt dort vom DAC 02h über den Mischer 0Ch zum grünen Line-Out hinten (14h) und zum
Kopfhörer vorn (1Bh), während der HDMI-Codec keinen analogen Ausgang hat. Den Controller kann
nur echte Hardware prüfen; DOSBox kennt kein HD Audio.

Auf dem Haswell spielt es so in sauberem Stereo, und die Lautstärke lässt sich regeln. Die
erste Fassung fand Controller, Codec und Weg, aber ihr Datenstrom lief nicht an. Die zweite
schreibt das Steuerregister des Datenstroms mit 32 Bit statt byteweise, löscht vorher das
Synchronisationsregister, schaltet bei Intel das Snooping ausdrücklich ein, liest die Position
auch aus dem DMA-Positionspuffer und prüft nach dem Start, ob sie sich bewegt. Damit lief es.
Die Position kam dabei aus `LPIB`, der Positionspuffer war nicht nötig. Am wahrscheinlichsten
lag es also am byteweisen Schreiben des Steuerregisters, das Linux immer mit 32 Bit schreibt.
Sicher ist das nicht, weil die zweite Fassung mehreres auf einmal geändert hat.

#### Ganz ohne Ton

Ohne Sound Blaster und ohne HD Audio (oder mit `/N`) wird die Musik genauso gemischt, nur in
einen Puffer, den niemand abspielt. Den Takt gibt dann statt der Karte der Timer 0 des PC (der
8253/8254, den auch das BIOS für seine Uhr benutzt):

* `timer_start` stellt ihn auf Modus 2 mit dem Teiler 55411. Bei 1.193.182 Hz Eingangstakt
  kommt so alle 46,4 ms ein Interrupt (IRQ 0), so oft wie beim Sound Blaster nach jeder Hälfte
  des Puffers. `rust_irq` behandelt diesen Interrupt wie den der Karte, nur ohne Bestätigung am
  DSP: Es mischt den nächsten Block, und der Renderer bekommt dieselben Daten im selben Takt.
* Die Uhr der Anzeige zählt diese Interrupts. Die Lage innerhalb eines Blocks liest
  `pit_position` aus dem Zähler des Timers (Port 43h zum Festhalten, dann Port 40h), so wie
  sonst aus dem DMA-Zähler.
* Beim Beenden bekommt der Timer seinen alten Teiler (65536, also 18,2 Hz) zurück. Das macht
  `RTRACK.COM` auf jedem Weg zurück zu DOS noch einmal, falls das Programm vorher mit einem
  Fehler endet.

Auch der Benchmark läuft so, samt Aufschlüsselung, und die Taktfrequenz misst er über den
Timer. Weil das Mischen auch ohne Ton stattfindet, kosten die Bilder dieselbe Rechenzeit wie
mit Ton. Getestet ist der Weg in DOSBox ohne Sound Blaster (`sbtype=none`, siehe Testen) und auf
einem Haswell-PC von 2013.

### Lautstärke

Unter DOS gibt es keine Lautstärkeregelung des Systems, deshalb hat das Programm eine eigene:
Pfeil hoch und runter, + und - im Ziffernblock oder + und - der Haupttastatur (auf deutscher
und US-Belegung). Es gibt 15 Stufen über der Stille, je 4 dB auseinander. Bei jeder Änderung
zeigt die Ansicht für anderthalb Sekunden „VOLUME“ und einen Balken (`vis_volume`, gezeichnet
vom Renderer). Wie die Lautstärke eingestellt wird, hängt von der Karte ab:

| Karte | Weg | Auflösung |
|---|---|---|
| Sound Blaster 16 (DSP 4.x) | Gesamtlautstärke des Mixers CT1745: Register 30h (links) und 31h (rechts), Bits 7–3 | 32 Stufen zu 2 dB; das Programm nimmt jede zweite |
| Sound Blaster Pro (DSP 3.x) und Kompatible | Gesamtlautstärke des Mixers CT1345: Register 22h, links im oberen, rechts im unteren Halbbyte | 8 Stufen; ein Tastendruck geht deshalb zwei Stufen des Programms weiter |
| Sound Blaster 2.0 (DSP 2.x), ohne Mixer | die Samples selbst, im Interrupt mit einem Faktor in 1/1024 multipliziert | 15 Stufen zu 4 dB |

Über den Mixer bleibt die volle Auflösung des Wandlers erhalten; leiser wird erst das analoge
Signal. Das ist vor allem bei den 8-Bit-Karten besser, weil leise Musik dort sonst nur noch
wenige Bits hätte. Ob ein Mixer da ist, prüft das Programm nicht nur an der DSP-Version: Es
schreibt einen geänderten Wert in das Register und liest ihn zurück, bevor die Wiedergabe
beginnt. Antwortet der Mixer nicht, regelt es wie beim Sound Blaster 2.0 die Samples. Die
Anzeige der Ansichten bekommt das Signal immer in voller Lautstärke.

Das Programm startet mit der Lautstärke, die der Mixer gerade hat, und stellt sie beim Beenden
wieder her, sodass andere Programme die gewohnte Einstellung vorfinden. Beim Sound Blaster 16
kann es lauter werden als nach dem Einschalten: Der Mixer startet bei 24 von 31 (−14 dB).

## Tastatur

Der Tastatur-Interrupt bleibt gesperrt; das Programm liest die Scancodes in der Hauptschleife
direkt vom Tastatur-Controller (Status an Port 64h, Daten an Port 60h). Weil das die rohen
Scancodes sind und keine Zeichen, hängt die Lage einer Taste von der Belegung ab; für + und -
reagiert das Programm deshalb auf die Tasten beider Belegungen, US und deutsch. Ein eigener
Interrupt-Handler wäre aufwendiger und bringt hier nichts, weil die Hauptschleife ohnehin
ständig läuft.

## Kommandozeile

```
RTRACK [options] [FILE.MOD]
  /M  add the Mandelbrot zoom (slow)
  /W  add the cube (slow)
  /V  add the voxel landscape (very slow)
  /B  benchmark: every view for 15 s, then a table (also in BENCH.TXT)
  /H  sound at 44.1 kHz instead of 22 kHz (Sound Blaster 16, costs speed)
  /X  VGA mode X with three pages instead of mode 13h (no waiting)
  /N  no sound (the timer runs the clock); without a Sound Blaster or
      HD Audio (Intel, today's PCs) the program does that by itself
  /?  this help
```

Mandelbrot-Zoom und Voxel-Landschaft brauchen auf einem Pentium und in DOSBox mehrere Sekunden
pro Bild, der Würfel mit seinen sechs lebenden Flächen ruckelt auf einem Pentium 133 stark.
Ohne Option springt die Taste V deshalb über sie hinweg. Der Lader überspringt Wörter,
die mit `/` oder `-` beginnen, bei der Suche nach dem Songnamen; `RTRACK.BIN` liest die Optionen
selbst aus der Kommandozeile im PSP und gibt dem Renderer mit `vis_set_views` die erlaubten
Ansichten vor.

`/B` (oder die Taste B) startet den Benchmark, den alle Editionen gemeinsam haben
(`src/vis_bench.rs`, beschrieben in der [README](../README.md#benchmark)). Er nimmt alle
Ansichten, auch die ohne Option, startet den Song von vorn und misst jede Ansicht 15 Sekunden
lang. Die Zeit kommt wie immer aus der Abspielposition des Sound Blasters (ohne Ton aus dem
Timer). Die Voxel misst er immer im groben Modus, dem Standard unter DOS, auch wenn vorher die
Taste R den feinen eingeschaltet hat. Während er läuft,
wartet die Hauptschleife nicht auf den Strahlrücklauf, sonst würde jede schnelle Ansicht
70 Bilder pro Sekunde zeigen. Die Tabelle erscheint auf dem Bildschirm (jede Taste schließt sie,
Esc beendet), beim Beenden in den Meldungen und in `BENCH.TXT`. `SET RTRACK=B3` misst 3 Sekunden
pro Ansicht und beendet das Programm danach von selbst; so läuft er in der CI.

Hat die CPU einen Zeitstempelzähler (`RDTSC`, ab Pentium; geprüft über `CPUID` in
`dos/rt.asm`), misst die Hauptschleife zusätzlich die Takte jeder Stufe eines Bildes:
Übernahme der Audiodaten mit FFT, Rust-Renderer, Palette und Umrechnung, DAC und Kopie in den
VGA-Speicher. Der Interrupt zählt die Takte, die er mit dem Mischen verbringt. Aus den Takten
und der Abspielzeit über den ganzen Benchmark ergibt sich die Taktfrequenz, damit lassen sich
die Takte in Millisekunden umrechnen. Außerdem rechnet das Programm aus, wie viele Bilder pro
Sekunde beim normalen Abspielen herauskämen: Dort wartet jedes Bild auf den nächsten
Strahlrücklauf, die Bilddauer wird also auf ganze 1/70 s aufgerundet. Beim Würfel teilt eine
Zeile `CUBE DRAW` die Zeit des Renderers weiter auf: die Texturen der Seiten, die Mandelbrot-Seite
(Rechnen und Kopieren) und das Füllen der Seiten auf dem Bildschirm. Diese zweite Tabelle
steht in den Meldungen und in `BENCH.TXT`. In DOSBox gibt es den Zähler nur mit
`cputype=pentium_slow`; der Benchmark-Lauf in der CI stellt das ein.

## Testen

* **Echte Hardware.** Ein Pentium 133 mit 96 MB RAM, einer Hercules Dynamite 128 (PCI, Tseng ET6000)
  und Sound Blaster 16, unter MS-DOS 5.0
  und im MS-DOS-Modus von Windows 98. Alle Ansichten laufen. Oszilloskop und 2D-Spektrum ruckeln
  leicht, der See braucht beim ersten Aufruf ein paar Sekunden für den Aufbau, die
  Demoszene-Effekte laufen, die Laufschrift aber weniger flüssig als im Emulator; Mandelbrot,
  Würfel und Voxel sind langsam und deshalb nur per Option dabei. Die Tests auf diesem Rechner haben Fehler gefunden, die kein Emulator
  gezeigt hat:
  * Unter DOS 5.0 stimmte die `BLASTER`-Einstellung nicht mit der Karte überein: kein Ton und
    ein stehendes Bild. Seitdem liest das Programm IRQ und DMA beim SB16 aus der Karte und
    meldet fehlende Interrupts.
  * Das 3D-Spektrum war zu langsam, um sich sichtbar zu bewegen, und die Mandelbrot-Fläche des
    Würfels wurde nie fertig. Seitdem Festkomma-Linien und kleinere Würfelflächen.
  * Der erste Aufbau des Sees dauerte so lange, dass das Programm eingefroren wirkte. Seitdem
    werden die Uferfunktionen nur einmal pro Zelle berechnet, und ein Wachhund meldet, falls die
    Hauptschleife wirklich hängt.
  * Sieben Benchmarks auf diesem Rechner haben die DOS-Edition danach Schritt für Schritt gut
    doppelt so schnell gemacht: Ton mit 22 kHz und eine kleinere FFT, Knopfleiste und
    Seitenleiste nur bei Änderungen, ein Mischer in Festkomma, ein Versuch mit dem Mode X und
    zuletzt der Würfel nach Art von Quake 1.
    Die ganze Geschichte mit allen Messungen und Erkenntnissen steht in [PENTIUM.md](PENTIUM.md).
* **Ein heutiger PC.** Ein Core i7-4770 (Haswell, 2013) unter FreeDOS, ohne Sound Blaster.
  Nötig waren HIMEMX ohne JEMMEX in der CONFIG.SYS, dann der Betrieb ohne Ton und schließlich
  der eigene Treiber für HD Audio, über den es jetzt mit Ton spielt (beim zweiten Versuch, siehe
  oben). Alle Ansichten laufen mit 70 Bildern pro Sekunde, nur der Mandelbrot-Zoom mit knapp
  40. Den Benchmark und was er über den Unterschied zum Pentium zeigt, beschreibt
  [PENTIUM.md](PENTIUM.md#7-zum-vergleich-ein-haswell-von-2013).
* **Linux-Testrahmen** (`dos/selftest.asm`, `dos/selftest_check.py`). Derselbe Rust-Code läuft
  als 32-Bit-Linux-Programm: Der Interrupt wird simuliert, Port-Zugriffe tun nichts, die
  Ladeadresse ist 0. Das prüft Mischer, Renderer, Palette und Umrechnung und liefert für jede
  Ansicht ein Bild. Mit Valgrind (`--tool=callgrind`) lässt sich hier auch messen, wo die
  Rechenzeit bleibt.
* **DOSBox in der CI** (`dos/dosbox_test.sh`). Der vollständige Weg mit Lader, Protected Mode,
  Sound Blaster 16 und VGA: einmal 8 Sekunden mit dem schnellen, einmal 30 Sekunden mit dem
  genauen CPU-Kern, mit Screenshots und der Ausgabe von `RTRACK.COM`. Die Umgebungsvariable
  `RTRACK=T8` lässt das Programm nach 8 Sekunden Wiedergabe von selbst enden. Ein dritter Lauf
  macht mit `RTRACK=B3` den Benchmark; die Tabelle steht auf der DOS-Seite. Ihre Zahlen hängen
  von der DOSBox-Einstellung `cycles` ab und taugen nur, um Verschlechterungen zu bemerken.
  Der Testrahmen kann den Benchmark ebenfalls laufen lassen (Ansicht 9), mit simulierter Zeit.
  Ein vierter Lauf startet DOSBox ohne Sound Blaster (`sbtype=none`): Das Programm muss dann
  ohne Ton mit dem Timer als Uhr spielen und sich normal beenden.
* **js-dos** (DOSBox im Browser) haben wir ausprobiert. Dessen Emulator stürzte in unseren Tests
  schon an der DOS-Eingabeaufforderung ab, unabhängig vom Rustracker. Die DOS-Seite zeigt
  deshalb die Bilder aus der CI.

## Grenzen

* Real-Mode-DOS ohne EMM386, QEMM oder Windows (siehe oben).
* Etwa 10 MB Erweiterungsspeicher, also ein Rechner mit 16 MB.
* Ohne HIMEM.SYS geht der Lader davon aus, dass der Speicher ab 1,1 MB frei ist, und erreicht
  über das BIOS nur die ersten 16 MB. Heutige BIOSe beantworten diese alte Frage (INT 15h,
  AH=88h) oft nicht mehr richtig; dort braucht es HIMEM.SYS oder HIMEMX.
* Der Timer-Interrupt ist während der Wiedergabe gesperrt (ohne Ton gehört er dem Programm);
  die DOS-Uhr bleibt in dieser Zeit stehen.
* Ton mit einem Sound Blaster oder einer kompatiblen Karte, oder über Intel HD Audio, wenn die
  Register des Controllers unter 4 GB liegen. Geprüft ist das auf einem Haswell mit Realtek
  ALC898; andere Codecs können Eigenheiten haben (externe Verstärker, die über GPIO
  eingeschaltet werden wollen), die das Programm nicht kennt.
* Mandelbrot, Würfel, Voxel und See sind für einen Pentium 133 zu aufwendig; sie laufen, aber
  langsam.
