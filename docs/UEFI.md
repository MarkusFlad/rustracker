# Die UEFI-Edition des Rustrackers

Dieses Dokument beschreibt, wie der Rustracker ohne DOS direkt von der Firmware eines heutigen
PCs startet: was er mit der DOS-Edition teilt, was die UEFI-Schicht anders macht und wie wir
sie ohne echten PC testen.

## Warum UEFI?

Die DOS-Edition braucht einen PC, der noch im alten BIOS-Modus starten kann. Die Firmware
heutiger PCs heißt UEFI; den BIOS-Modus bietet sie nur noch über ein Kompatibilitätsmodul (CSM),
und das fehlt bei vielen PCs seit etwa 2020 ganz. Dort startet kein DOS mehr. Ein
UEFI-Programm dagegen startet die Firmware selbst, so wie sonst den Lader eines
Betriebssystems: Liegt es als `\EFI\BOOT\BOOTX64.EFI` auf einem FAT-formatierten USB-Stick,
steht der Stick im Boot-Menü des PCs.

Ein UEFI-Programm läuft im 64-Bit-Modus. Die Firmware hat Paging schon eingeschaltet und bildet
den Speicher eins zu eins ab: Eine physische Adresse ist ein Zeiger. Solange das Programm die
Firmware nicht verabschiedet (`ExitBootServices`), stellt sie ihre *Boot Services* bereit:
Speicher, Timer, Tastatur, Bildschirm, Dateien. Der Rustracker bleibt die ganze Zeit in
diesem Zustand und kehrt am Ende zur Firmware zurück.

## Überblick

| Datei | Sprache | Aufgabe |
|---|---|---|
| `uefi/uefi.rs` | Rust | die UEFI-Schicht: Tabellen der Firmware, Timer-Event, Bildschirm (GOP), Tastatur, Dateien, Optionen, Ablauf |
| `uefi/rtrack.rs` | Rust | Wurzel des Crates: bindet `src/` mit `--cfg dos` ein und dazu `dos/play.rs` und `dos/hda.rs` |
| `uefi/rt64.asm` | Assembler, 64 Bit | `memcpy` und Co., Ports, Gerätespeicher, Zeitstempelzähler |
| `uefi/harness.c` | C | Testprogramm für Linux, das die Firmware spielt, mit nachgebildetem HD-Audio-Controller |
| `uefi/qemu_test.sh` | Shell | startet das Programm in QEMU mit der OVMF-Firmware und einem HD-Audio-Gerät |
| `uefi/build.sh`, `uefi/package.sh` | Shell | bauen und packen |
| `dos/play.rs` | Rust | gemeinsam mit DOS: Mischen Block für Block, Renderer-Slots, Uhr der Anzeige, Tasten, Hauptschleife, Benchmark-Details |
| `dos/hda.rs`, `src/hda_codec.rs` | Rust | gemeinsam mit DOS: der Treiber für Intel HD Audio |

Die UEFI-Schicht hat rund 1 300 Zeilen Rust und 140 Zeilen Assembler. Alles andere ist das
DOS-Programm: derselbe Renderer mit denselben `cfg(dos)`-Abweichungen (320 × 200, Festkomma-Mischer,
kleinere Würfelflächen), derselbe HD-Audio-Treiber, dieselbe Hauptschleife und derselbe
Benchmark. Deshalb sind die Benchmark-Werte beider Editionen direkt vergleichbar: Auf demselben
PC unterscheiden sie sich nur darin, wie das Bild auf den Schirm kommt.

## Was DOS und UEFI teilen

Damit es nicht zwei Kopien gibt, die auseinanderlaufen, steht der gemeinsame Teil in
`dos/play.rs`. Er ist ein Untermodul der jeweiligen Plattform-Schicht (`dos/dos.rs` oder
`uefi/uefi.rs`) und benutzt, was diese bereitstellt:

| Funktion | DOS | UEFI |
|---|---|---|
| `log_byte` | Puffer im konventionellen Speicher, den der Lader ausgibt | Puffer, am Ende auf die Konsole und in `RTRACK.LOG` |
| `next_key` | Scancodes vom Tastatur-Controller | Tasten der Firmware, übersetzt in dieselben Scancodes |
| `present` | Palette, Umrechnung, Strahlrücklauf, VGA-Speicher | Umrechnung ins Pixelformat, höchstens 70 Bilder pro Sekunde, Framebuffer |
| `block_position` | DMA-Zähler oder Timer 0 | Zeitstempelzähler (nur ohne Ton) |
| `volume_hw` | Mixer des Sound Blasters oder Verstärker des Codecs | Verstärker des Codecs |
| `irq_disable`, `irq_enable` | `cli`, `sti` | Prioritätsstufe der Firmware anheben und zurücksetzen |
| `udelay` | Lesen von Port 80h | Zeitstempelzähler |
| `hda_memory` | statisches Feld im Programm | Seiten unterhalb von 4 GB von der Firmware |

Die Trennung ist bit-genau: Der DOS-Testrahmen liefert vorher und nachher dieselben Bilder und
Meldungen.

## Bauen ohne `core`

Rust kennt ein eigenes UEFI-Ziel, `x86_64-unknown-uefi`. Es rechnet aber ohne SSE mit
Gleitkomma in Software (`-mmx,-sse,+soft-float`), weil die UEFI-Spezifikation nicht garantiert,
dass Interrupt-Routinen der Firmware die SSE-Register retten. Für einen Renderer, der fast nur
aus Gleitkomma besteht, wäre das viel zu langsam, und die Hilfsfunktionen dafür gibt es ohne
`core` nicht. Die Firmware selbst ist da großzügiger: Die verbreitete Implementierung
(EDK II, auf der auch AMI und Insyde aufbauen) sichert den SSE-Zustand in jedem Interrupt,
und für x64 legt die Spezifikation sogar den Anfangszustand des SSE-Steuerregisters fest.

`uefi/build.sh` übersetzt deshalb für `x86_64-pc-windows-msvc`. Das Ziel liefert genau, was
UEFI braucht: Objektdateien im PE/COFF-Format und die Aufrufkonvention von Microsoft, die auch
UEFI verwendet. Wie unter DOS wird keine einzige Funktion des Betriebssystems aufgerufen; der
Sprachkern kommt aus `preview/minicore_lang.rs`. Der Linker `lld-link` macht daraus mit
`/subsystem:efi_application` eine EFI-Anwendung. Das Ergebnis ist rund 260 KB groß und
vollständig positionsunabhängig (nur relative Sprünge und Adressen), sodass die Firmware es an
jede Adresse laden kann. Damit Firmware, die einen Abschnitt `.reloc` erwartet, nicht stolpert,
legt `rt64.asm` eine einzige absolute Adresse an.

Zwei Kleinigkeiten verlangt das Windows-Ziel: das Symbol `_fltused`, mit dem der Compiler die
Verwendung von Gleitkomma markiert, und `__chkstk`, das er vor Funktionen mit mehr als 4 KB
Stapel aufruft. Unter Windows tastet es die Schutzseiten des Stapels ab; der Stapel der Firmware
hat keine, also kehrt es einfach zurück.

## Die Firmware-Tabellen

Die Firmware übergibt dem Programm zwei Werte: einen Griff auf das eigene Abbild und einen
Zeiger auf die *System Table*. Darin stehen die Konsole (Ein- und Ausgabe) und die Tabellen der
Boot und Runtime Services: Strukturen aus Funktionszeigern in festgelegter Reihenfolge.
`uefi/uefi.rs` beschreibt sie als `#[repr(C)]`-Strukturen, mit Funktionszeigern für alles, was
es aufruft, und `usize` als Platzhalter für den Rest. Weitere Dienste kommen als *Protokolle*:
Strukturen, die die Firmware zu einer GUID herausgibt. Das Programm braucht vier:

* *Loaded Image*: wo das Programm liegt (Gerät und Pfad) und die Kommandozeile der UEFI-Shell,
* *Simple File System* des Geräts: Dateien lesen und schreiben,
* *Graphics Output* (GOP): Bildschirmmodi, Framebuffer, Kopierfunktion,
* die Textkonsole aus der System Table für Tastatur und Meldungen.

Als Erstes schaltet das Programm den Watchdog der Firmware ab, der sonst nach fünf Minuten neu
startet, und misst den Takt des Zeitstempelzählers an der Warteschleife `Stall` der Firmware
(20 ms).

## Der Weg des Klangs

Unter DOS meldet sich ein Interrupt (Sound Blaster oder Timer 0), wenn ein Block gespielt ist.
Unter UEFI gehören die Interrupts der Firmware. Was ein Programm bekommen kann, ist ein
*Timer-Event*: Die Firmware ruft eine Funktion des Programms periodisch auf, aus ihrem
Timer-Interrupt heraus, auf der Prioritätsstufe `TPL_CALLBACK`. Das Programm bittet um alle
2 ms; wie oft es wirklich kommt, hängt vom Timer der Firmware ab und steht am Ende in den
Meldungen. Bei OVMF sind es 100 Aufrufe pro Sekunde, auf dem Gigabyte-Board des Haswell nur 18:
Dessen Firmware lässt ihren Timer mit den 18,2 Hz des alten PC-BIOS laufen. Die Funktion `tick` macht dasselbe wie Timer 0 unter DOS: Hat der
HD-Audio-Strom einen Block verlassen, mischt sie den nächsten hinein (`block_done` aus
`play.rs`).

Weil ein Timer-Event seltener und unregelmäßiger kommen kann als Timer 0, spielt der Strom unter
UEFI aus vier Blöcken statt zwei Hälften: 93 ms bei 44,1 kHz. Auf dem Haswell war das nötig: Mit
zwei Hälften (46 ms) hätte der Strom zwischen zwei Aufrufen im Abstand von 55 ms alte Daten
wiederholt; mit vier Blöcken bleiben nach dem Verlassen eines Blocks 70 ms, bis er wieder dran
ist. `dos/hda.rs` nimmt die Zahl der
Blöcke von der Plattform (`HDA_BLOCKS`); die Uhr der Anzeige rechnet in `audio_ms` mit beliebig
vielen Blöcken. Der Renderer hält acht Slots und sucht den zur Uhrzeit passenden, deshalb macht
der größere Vorlauf beim Mischen nichts aus.

Wo DOS mit `cli` den Interrupt aussperrt (beim Umsetzen der Song-Position oder beim Abholen
eines Blocks für den Renderer), hebt die UEFI-Schicht die eigene Prioritätsstufe auf
`TPL_CALLBACK` an (`RaiseTPL`); die Firmware hält das Timer-Event so lange zurück. Der
SSE-Zustand des Hauptprogramms ist im Timer-Event sicher: Die Firmware rettet ihn im Interrupt.

Speicher, den der HD-Audio-Controller liest (Befehlsringe, Beschreibungsliste, Puffer), holt
das Programm mit `AllocatePages` unterhalb von 4 GB, weil der Treiber 32-Bit-Adressen in die
Register schreibt. Für kurze Wartezeiten nimmt der Treiber unter UEFI den
Zeitstempelzähler statt Port 80h: In virtuellen Maschinen ist ein Portzugriff viel schneller als
die Mikrosekunde auf echter Hardware, und der Start des Stroms sähe dann zu früh nach, ob er
sich bewegt. Aus demselben Grund wartet `hda_start` inzwischen bis zu 100 ms statt 20 ms: Ein
emulierter Controller bewegt seine Position erst, wenn seine Tonausgabe Daten holt.

Ohne HD Audio (oder mit `/N`) läuft die Uhr über den Zeitstempelzähler: Das Timer-Event mischt
so viele Blöcke, wie seit dem Start fällig sind, in einen Puffer, den niemand spielt.

## Der Weg des Bildes

Der Renderer zeichnet wie unter DOS 320 × 200 Pixel in RGBA. GOP bietet die Modi des
Bildschirms an, oft die eigene Auflösung des Monitors und ein paar kleinere. Das Programm wählt
den kleinsten Modus mit mindestens 640 × 400 Pixeln, meist 640 × 480, und vergrößert das Bild
um einen ganzen Faktor (dort zweifach), mittig mit schwarzem Rand. Ein kleiner Modus heißt
wenig zu schreiben; wie schnell der Framebuffer beschreibbar ist, legt die Firmware fest, und
ungepuffert schreibt sich ein großer Modus langsam. Mit `/G` bleibt der Modus der Firmware, und
das Bild wird so groß, wie es passt (bis achtfach).

`present` geht in zwei Schritten vor. Zuerst rechnet es jedes Pixel ins Format des Bildschirms
um (Bytes R, G, B oder B, G, R) und vergleicht es mit dem, was schon auf dem Schirm steht; pro
Zeile merkt es sich die erste und letzte geänderte Spalte. In der Benchmark-Tabelle ist das die
Spalte PAL. Dann wartet es im normalen Spiel bis zur nächsten 1/70 Sekunde, wie DOS auf den
Strahlrücklauf, und schreibt nur die geänderten Zeilenstücke vergrößert in den Framebuffer
(Spalte VGA). Einen Strahlrücklauf, auf den man warten könnte, kennt GOP nicht.

Manche Firmware bietet keinen Framebuffer an oder nur eines mit eigenen Bitmasken. Dann
schreibt das Programm die vergrößerten Zeilenstücke in einen Zwischenpuffer und lässt sie von
der Kopierfunktion `Blt` der Firmware auf den Schirm bringen.

Am Ende stellt das Programm den alten Modus wieder her, löscht die Textkonsole und gibt dort
seine Meldungen aus.

## Tastatur und Dateien

Die Tastatur liest das Programm über die Textkonsole der Firmware (`ReadKeyStroke`). Sie
liefert Zeichen und für Pfeile und Escape eigene Codes. `key_code` übersetzt beides in die
Scancodes der DOS-Edition, sodass `handle_key` aus `play.rs` unverändert bleibt. Eine Falle:
Die Firmware nimmt meist die amerikanische Tastaturbelegung an. Die Tasten + und - einer
deutschen Tastatur kommen dann als `]` und `/` an, weil sie dort liegen; beide regeln deshalb
ebenfalls die Lautstärke.

Dateien liest und schreibt das Programm über das Dateisystem des Geräts, von dem es gestartet
wurde. Den eigenen Ordner findet es im Gerätepfad des Abbilds (Knoten vom Typ 4/4, zum Beispiel
`\EFI\BOOT\BOOTX64.EFI`). Dort sucht es `RTRACK.CFG` mit Optionen und Song, dann den Song
selbst (ohne Angabe `NEON.MOD`, zur Not im Hauptverzeichnis). Startet die UEFI-Shell das
Programm, kommen Optionen auch von ihrer Kommandozeile. Am Ende schreibt das Programm seine
Meldungen nach `RTRACK.LOG` und nach einem Benchmark die Tabelle nach `BENCH.TXT`.

## Testen

Einen PC mit UEFI gibt es in der Testumgebung nicht, QEMU auch nicht. Getestet wird deshalb
zweifach.

**Testrahmen ohne Firmware (`uefi/harness.c`).** `uefi/build.sh harness` übersetzt denselben
Rust-Code zusätzlich für Linux und verbindet ihn mit einem C-Programm, das die Firmware spielt:
Speicher, Prioritätsstufen, ein Timer-Event über ein Signal (standardmäßig alle 10 ms wie
OVMF), `Stall`, Textkonsole, GOP mit Framebuffer oder nur `Blt`, Gerätepfad und ein
Dateisystem auf einem Linux-Ordner. Tasten kommen nach Fahrplan. Mit `-a` gibt es zusätzlich
einen HD-Audio-Controller mit Konfigurationsraum, Registern, Befehlsringen und einem kleinen
Codec (DAC 2 an Line-Out 3, wie QEMUs `hda-output`). Sein Ausgabestrom „spielt“ den Puffer in
Echtzeit ab, schreibt ihn auf Wunsch als WAV und zählt Blöcke, die zweimal unverändert
drankommen, also nicht rechtzeitig nachgemischt wurden. Der Testrahmen prüft das Bild
(schwarzer Rand, gleichmäßig vergrößerte Pixel, nicht einfarbig) und den Ton (DAC auf Strom 1,
Line-Out an, gleiche Formate, genug Klang, kein Block doppelt). Was er abspielt, korreliert mit
dem nativen Gleitkomma-Rendern des Songs zu 0,9995.

**QEMU mit OVMF (`uefi/qemu_test.sh`, nur in der CI).** Die CI startet `BOOTX64.EFI` von einem
virtuellen FAT-Laufwerk in QEMU mit der UEFI-Firmware OVMF, einer Standard-VGA und einem
HD-Audio-Controller mit QEMUs Ausgabe-Codec, der in eine WAV-Datei schreibt. `RTRACK.CFG`
enthält `/T15 /O`: 15 Sekunden spielen, dann die Maschine ausschalten. Geprüft werden die
Meldungen auf der seriellen Konsole und der Inhalt der WAV-Datei; Screenshots kommen über den
QEMU-Monitor. Dieser Schritt blockiert die CI noch nicht.

Zum Ausprobieren auf dem eigenen Rechner:

```sh
uefi/build.sh harness
mkdir -p /tmp/vol/EFI/BOOT && cp uefi/out/BOOTX64.EFI uefi/out/NEON.MOD /tmp/vol/EFI/BOOT/
uefi/out/harness /tmp/vol -c 'x.efi /T8' -a -w /tmp/hda.wav -k '2000:v,4000:v' -o /tmp/bild.ppm
```

## Auf dem Haswell

Der erste echte PC war der Core i7-4770 (Haswell, 2013) mit Gigabyte-Board, auf dem auch die
DOS-Edition läuft. Gestartet über den „UEFI:“-Eintrag im Boot-Menü, spielte das Programm auf
Anhieb mit Ton:

```
HD Audio at 00:1B.0 (8086:8C20): codecs 0004, codec 2 (10EC:0899), 44100 Hz, 14<0C<02 1B<0C<02
Screen 640 x 480 (mode 2 of 5), picture enlarged 2 times, framebuffer at 00000000E0000000
Stopped after 7832 blocks (HD Audio), timer event 18 times per second.
```

Der Codec ist derselbe Realtek ALC898 mit denselben Wegen wie unter DOS. Der Benchmark erreicht
620,7 statt 270,4 unter DOS. Die Ansichten mit wenigen geänderten Pixeln laufen zehnmal so
schnell, weil die Kopie praktisch wegfällt. Mandelbrot-Zoom und See dagegen bremst der
Framebuffer, den die Firmware ungepuffert lässt: 8,2 ms für ein vollständig geändertes Bild
(1 MB). Der Vergleich im Einzelnen steht in [PENTIUM.md](PENTIUM.md#derselbe-haswell-unter-uefi).

## Grenzen

* Die Firmware lässt den Framebuffer ungepuffert. Write-Combining (über die MTRR oder die
  Seitentabellen) oder breitere Schreibzugriffe würden Mandelbrot-Zoom und See beschleunigen.
* Die Spalte 70HZ des Benchmarks rechnet wie unter DOS mit ganzen Bildwechseln, obwohl die
  UEFI-Fassung keinen Strahlrücklauf abwartet; bei Bildern über 14,3 ms unterschätzt sie das
  normale Abspielen.
* Secure Boot muss ausgeschaltet sein; das Programm ist nicht signiert.
* Stürzt das Programm ab, zeigt die Firmware ihre eigene Meldung und bleibt stehen. Anders als
  unter DOS hält dann niemand den HD-Audio-Strom an, und er wiederholt seinen Puffer.
* Register des HD-Audio-Controllers oberhalb von 4 GB übergeht der Treiber (wie unter DOS); dann
  spielt das Programm ohne Ton.
* Nur x86-64. Die seltenen PCs mit 32-Bit-UEFI (manche Tablets) starten `BOOTX64.EFI` nicht.
