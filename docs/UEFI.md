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
| `uefi/rtrack.rs` | Rust | Wurzel des Crates: bindet `src/` mit `--cfg uefi` ein und dazu `dos/play.rs` und `dos/hda.rs` |
| `uefi/rt64.asm` | Assembler, 64 Bit | `memcpy` und Co., Ports, Gerätespeicher, Zeitstempelzähler, CPUID, MTRR, Kopieren in den Framebuffer |
| `uefi/harness.c` | C | Testprogramm für Linux, das die Firmware spielt, mit nachgebildetem HD-Audio-Controller |
| `uefi/qemu_test.sh` | Shell | startet das Programm in QEMU mit der OVMF-Firmware und einem HD-Audio-Gerät |
| `uefi/build.sh`, `uefi/package.sh` | Shell | bauen und packen |
| `dos/play.rs` | Rust | gemeinsam mit DOS: Mischen Block für Block, Renderer-Slots, Uhr der Anzeige, Tasten, Hauptschleife, Benchmark-Details |
| `dos/hda.rs`, `src/hda_codec.rs` | Rust | gemeinsam mit DOS: der Treiber für Intel HD Audio |

Die UEFI-Schicht hat rund 1 450 Zeilen Rust und 240 Zeilen Assembler. Hauptschleife, Mischen,
Benchmark und HD-Audio-Treiber kommen aus der DOS-Edition. Den Renderer übersetzt sie mit
`--cfg uefi`: so wie im Browser, aber mit Platz für 1920 × 1200 Pixel und mit dem
Festkomma-Mischer der DOS-Edition. Gezeichnet wird in der Auflösung des Bildschirms, am liebsten
in Full HD.

Die erste Fassung rechnete noch mit `--cfg dos` genau wie DOS in 320 × 200, mit kleineren
Würfelflächen und Linien in Festkomma; aus ihr stammt der Vergleich mit DOS in
[PENTIUM.md](PENTIUM.md#derselbe-haswell-unter-uefi). 320 × 200 gibt es heute noch mit `/L`,
aber mit den Einstellungen des Browsers, also nicht mehr genau wie unter DOS gerechnet.

## Was DOS und UEFI teilen

Damit es nicht zwei Kopien gibt, die auseinanderlaufen, steht der gemeinsame Teil in
`dos/play.rs`. Er ist ein Untermodul der jeweiligen Plattform-Schicht (`dos/dos.rs` oder
`uefi/uefi.rs`) und benutzt, was diese bereitstellt:

| Funktion | DOS | UEFI |
|---|---|---|
| `log_byte` | Puffer im konventionellen Speicher, den der Lader ausgibt | Puffer, am Ende auf die Konsole und in `RTRACK.LOG` |
| `next_key` | Scancodes vom Tastatur-Controller | Tasten der Firmware, übersetzt in dieselben Scancodes; Schritte des Mausrads als Lautstärketasten |
| `next_click` | keiner (keine Maus) | Klick der Maus oder Berührung, an der Stelle des Zeigers im Bild |
| `present` | Palette, Umrechnung, Strahlrücklauf, VGA-Speicher | Änderungen suchen, höchstens 70 Bilder pro Sekunde, Pixelformat, Framebuffer |
| `RETRACE` | ja: die Spalte 70HZ des Benchmarks zählt ganze Bildwechsel | nein: ein Bild dauert mindestens 1/70 s |
| `block_position` | DMA-Zähler oder Timer 0 | Zeitstempelzähler (nur ohne Ton) |
| `volume_hw` | Mixer des Sound Blasters oder Verstärker des Codecs | Verstärker des Codecs |
| `irq_disable`, `irq_enable` | `cli`, `sti` | Prioritätsstufe der Firmware anheben und zurücksetzen |
| `udelay` | Lesen von Port 80h | Zeitstempelzähler |
| `hda_memory` | statisches Feld im Programm | Puffer unterhalb von 4 GB, über PCI I/O für den Controller freigegeben |
| `hda_registers` | Register unter 4 GB, darüber keine | jede Adresse, die die Seitentabellen abbilden |

Dazu kommen die Größe der Bilder (`FRAME_W`, `FRAME_H`, unter DOS 320 × 200) und die Größe der
Schrift (`FRAME_CSS`), die die UEFI-Schicht nach dem Bildschirmmodus setzt. Die Trennung ist
bit-genau: Der DOS-Testrahmen liefert vorher und nachher dieselben Bilder und Meldungen.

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
Dessen Firmware lässt ihren Timer mit den 18,2 Hz des alten PC-BIOS laufen. Die Funktion `tick`
macht dasselbe wie Timer 0 unter DOS: Hat der HD-Audio-Strom einen Block verlassen, mischt sie
den nächsten hinein (`block_done` aus `play.rs`).

Weil ein Timer-Event seltener und unregelmäßiger kommen kann als Timer 0, spielt der Strom unter
UEFI aus acht Blöcken statt zwei Hälften: 186 ms bei 44,1 kHz. Die erste Fassung hatte vier
(93 ms). Auf dem Haswell reichte das gerade: Mit zwei Hälften (46 ms) hätte der Strom zwischen
zwei Aufrufen im Abstand von 55 ms alte Daten wiederholt, mit vier Blöcken blieben nach dem
Verlassen eines Blocks 70 ms, bis er wieder dran war. Damit der Ton nicht allein am Takt der
Firmware hängt, sieht außerdem die Hauptschleife nach (`poll_now`): vor und nach jedem Bild,
beim Warten auf die nächste 1/70 Sekunde und beim Kopieren nach jeweils 256 Zeilen.
`dos/hda.rs` nimmt die Zahl der Blöcke von der Plattform (`HDA_BLOCKS`); die Uhr der Anzeige
rechnet in `audio_ms` mit beliebig vielen Blöcken. Der Renderer hält acht Slots und sucht den
zur Uhrzeit passenden, deshalb macht der größere Vorlauf beim Mischen nichts aus.

Wo DOS mit `cli` den Interrupt aussperrt (beim Umsetzen der Song-Position oder beim Abholen
eines Blocks für den Renderer), hebt die UEFI-Schicht die eigene Prioritätsstufe auf
`TPL_CALLBACK` an (`RaiseTPL`); die Firmware hält das Timer-Event so lange zurück. Genauso
schützt sich `poll_now`. Der SSE-Zustand des Hauptprogramms ist im Timer-Event sicher: Die
Firmware rettet ihn im Interrupt.

Speicher, den der HD-Audio-Controller liest (Befehlsringe, Beschreibungsliste, Puffer), holt
das Programm für jeden Controller, den es versucht, beim PCI-I/O-Protokoll der Firmware
(`AllocateBuffer`, dann `Map` als gemeinsamen Puffer): unterhalb von 4 GB, weil der Treiber
32-Bit-Adressen in die Register schreibt, und für genau dieses Gerät freigegeben (warum, steht
unter [Auf dem MSI-Laptop](#auf-dem-msi-laptop)). Findet es kein PCI I/O für das Gerät, nimmt es
Seiten von `AllocatePages`. Die Register selbst dürfen unter UEFI oberhalb von 4 GB liegen, wo neuere
Laptops die Geräte ihres Chipsatzes einblenden: `hda_registers` sieht dann in den
Seitentabellen nach, ob die Firmware die Adresse abbildet, und gibt sie sonst nicht heraus.
Gesucht wird der Controller wie unter DOS über den PCI-Konfigurationsraum, Gerät für Gerät, bis
einer einen Codec mit analogem Ausgang hat; wie er sich erkennen lässt, steht unter
[Auf dem MSI-Laptop](#auf-dem-msi-laptop). Für kurze Wartezeiten nimmt der Treiber unter UEFI den
Zeitstempelzähler statt Port 80h: In virtuellen Maschinen ist ein Portzugriff viel schneller als
die Mikrosekunde auf echter Hardware, und der Start des Stroms sähe dann zu früh nach, ob er
sich bewegt. Aus demselben Grund wartet `hda_start` inzwischen bis zu 100 ms statt 20 ms: Ein
emulierter Controller bewegt seine Position erst, wenn seine Tonausgabe Daten holt.

Ohne HD Audio (oder mit `/N`) läuft die Uhr über den Zeitstempelzähler: Das Timer-Event mischt
so viele Blöcke, wie seit dem Start fällig sind, in einen Puffer, den niemand spielt.

## Der Weg des Bildes

GOP bietet die Modi des Bildschirms an, oft die eigene Auflösung des Monitors und ein paar
kleinere. Das Programm nimmt 1920 × 1080, wenn die Firmware den Modus anbietet, sonst den
größten, den der Renderer füllen kann (höchstens 1920 Pixel breit und 1920 × 1200 Pixel groß),
und zeichnet in dieser Größe. Die Schrift wird so groß wie in einem Browser bei 100 % auf einem
Full-HD-Schirm. Mit `/G` bleibt der Modus der Firmware; ist er größer, etwa 3840 × 2160,
zeichnet der Renderer die Hälfte (oder ein Drittel …) und das Programm vergrößert ganzzahlig.
Mit `/L` zeichnet der Renderer 320 × 200 wie unter DOS, im kleinsten Modus von mindestens
640 × 400, meist 640 × 480 mit zweifach vergrößertem Bild.

`present` geht in zwei Schritten vor. Zuerst sucht es in jeder Zeile das Stück, das sich seit
dem letzten Bild geändert hat: Es vergleicht das neue Bild mit einer Kopie des letzten, je zwei
Pixel auf einmal, von links bis zum ersten Unterschied und von rechts bis zum letzten, und
übernimmt das Stück dazwischen in die Kopie. In der Benchmark-Tabelle ist das die Spalte PAL;
in Full HD heißt das 16 MB lesen, im Testrahmen 1,5 bis 3 ms. Dann wartet es im normalen Spiel bis zur
nächsten 1/70 Sekunde, wie DOS auf den Strahlrücklauf; einen Strahlrücklauf, auf den man warten
könnte, kennt GOP nicht. Zuletzt rechnet es die geänderten Stücke ins Pixelformat des
Bildschirms um (Bytes R, G, B oder B, G, R), vergrößert sie, falls nötig, und schreibt sie in
den Framebuffer (Spalte VGA).

**Write-Combining.** Die Firmware lässt den Framebuffer ungepuffert: Jeder Schreibzugriff geht
einzeln über den Bus. Auf dem Haswell kostete so ein Full-HD-Bild (8 MB) 46 ms. Mit
Write-Combining sammelt der Prozessor die Schreibzugriffe in Puffern und schickt sie als ganze
Bursts. Welche Art von Speicher ein Bereich ist, legen zwei Mechanismen des Prozessors fest, die
zusammenwirken: die MTRR (Memory Type Range Registers), die physische Adressbereiche
beschreiben, und die Seitenattribute in den Seitentabellen, die über eine Tabelle von acht
Einträgen (PAT, Page Attribute Table) ebenfalls einen Speichertyp wählen. Ungepuffert in den
MTRR und Write-Combining in den Seitenattributen ergibt Write-Combining; so machen es die
Betriebssysteme. Die UEFI-Schicht versucht es auf beiden Wegen, in dieser Reihenfolge:

1. **Seitenattribute** (`framebuffer_wc_pat`). Eintrag 5 der PAT, ab Werk „write-through“ und von
   der Firmware nicht benutzt, wird Write-Combining. Dann sucht das Programm in den
   Seitentabellen der Firmware (ab CR3) die Einträge, die den Framebuffer abbilden, und lässt sie
   auf Eintrag 5 zeigen. Viele Firmwares bilden den Speicher mit 1-GB-Seiten ab; im selben
   Gigabyte liegen aber auch die Register anderer Geräte, etwa des HD-Audio-Controllers, und die
   müssen ungepuffert bleiben. Eine 1-GB-Seite teilt das Programm deshalb erst in 512 Seiten von
   2 MB mit denselben Attributen auf und ändert nur die, die den Framebuffer enthalten. Auf 2 MB
   aufgerundet bleibt das im Speicherfenster der Grafik, denn das ist mindestens so groß und so
   ausgerichtet. Liegen dort Seiten von 4 KB, ändert es diese. Vorher prüft es, ob alle Ebenen der
   Tabellen da sind, und merkt sich jeden alten Eintrag. Einträge schreibt `rt_write_pt` mit
   kurz abgeschaltetem Schreibschutz (CR0.WP), falls die Firmware ihre Tabellen schützt; danach
   leert `rt_flush_tlb` den Übersetzungspuffer. Die PAT schreibt `rt_pat_write` mit
   abgeschalteten und geleerten Caches, wie es Intels Handbuch verlangt.
2. **MTRR** (`framebuffer_wc_mtrr`), falls die Seitentabellen anders aussehen als erwartet. Ein
   variables MTRR beschreibt einen Bereich, dessen Größe eine Zweierpotenz ist und der auf diese
   Größe ausgerichtet sein muss. Das Programm sucht ein freies, prüft, dass kein anderes den
   Bereich schon abdeckt (überlappende MTRR mit „ungepuffert“ ergeben ungepuffert), und setzt
   den Bereich auf Write-Combining, bei 1920 × 1080 die 8 MB ab dem Anfang des Framebuffers.

Der erste Full-HD-Lauf auf dem Haswell hatte nur den zweiten Weg, und der scheiterte: MTRR 0
der Firmware deckt den Framebuffer schon ab. Deshalb kam der erste Weg dazu; mit ihm kopiert der
Haswell ein Full-HD-Bild in 4,9 statt 45,8 ms.

Am Ende gibt `screen_done` alles zurück: Seitentabellen, PAT und MTRR, jeweils mit den alten
Werten. Mit `/U` lässt das Programm den Framebuffer ungepuffert, falls ein PC mit den
geänderten Seitentabellen Ärger macht.

Auch das Schreiben selbst ist bedacht: Eine einfache Kopierschleife verwandelt der Compiler in
`memcpy`, und das kopiert mit `rep movsb`, in ungepufferten Speicher Byte für Byte. `rt_copy32`
schreibt deshalb immer 8 Bytes auf einmal.

Manche Firmware bietet keinen Framebuffer an oder nur einen mit eigenen Bitmasken. Dann
schreibt das Programm die Zeilenstücke in einen Zwischenpuffer und lässt sie von der
Kopierfunktion `Blt` der Firmware auf den Schirm bringen.

Am Ende stellt das Programm den alten Modus wieder her, löscht die Textkonsole und gibt dort
seine Meldungen aus.

## Wo der Framebuffer liegt

Unter DOS liegt das Bild an einer festen Adresse: A0000h ist seit dem IBM-PC das Fenster der VGA,
und jede Grafikkarte bedient es. Unter UEFI gibt es keine feste Adresse. Beim Start verteilt die
Firmware Adressbereiche an alle PCI-Geräte (ihre BARs), und erst das Graphics Output Protocol
sagt, wo im Speicherfenster der Grafik das Bild liegt und wie es aufgebaut ist: `FrameBufferBase`,
Größe, Pixel pro Zeile, Pixelformat. Ein Programm, das eine Adresse fest einbaut, schreibt auf
einem anderen PC in die Register eines fremden Geräts oder in Arbeitsspeicher. Schon auf
demselben PC kann sich die Adresse verschieben, nach einem BIOS-Update, mit einer anderen
Aperture-Größe im Setup oder mit einer eingesteckten Grafikkarte.

Auf dem Haswell meldete GOP `E0000000`, in 640 × 480 wie in Full HD. Dahinter steckt die
integrierte Grafik (HD 4600, Gerät 00:02.0), die keinen eigenen Videospeicher hat. Drei Dinge
spielen zusammen:

![Vom Prozessor auf den Schirm: Aperture, GTT und abgezweigter Arbeitsspeicher](img/uefi-gtt.svg)

- **Abgezweigter Arbeitsspeicher.** Das BIOS nimmt oben vom Arbeitsspeicher unter 4 GB ein
  Stück für die Grafik weg, das DSM (Data Stolen Memory, im Setup meist „DVMT Pre-Allocated“),
  und direkt darunter das GSM für die GTT, meist 2 MB. Für das Betriebssystem ist beides
  reserviert, und der Prozessor kommt dort nicht direkt hinein: Der Chipsatz sperrt solche
  Zugriffe.
- **Die GTT (Graphics Translation Table).** Sie ist eine Seitentabelle der Grafik mit einer
  einzigen Ebene: 2 MB aus Einträgen zu 4 Byte, also 524 288 Einträge für Seiten von 4 KB und
  2 GB Adressraum der Grafik. Eintrag *n* sagt, auf welche physische Seite die Grafikadresse
  *n* · 4096 zeigt. Beim Haswell hat ein Eintrag 32 Bit: Bit 0 heißt gültig, die Bits 1 bis 3
  und 11 regeln, wie die Grafik die Seite im Cache hält, und die Bits 12 bis 31 und 4 bis 10
  enthalten die Bits 12 bis 31 und 32 bis 38 der physischen Adresse.
- **Zwei Fenster für den Prozessor.** Die Grafik meldet zwei Speicherbereiche als BARs. BAR2,
  die Aperture (GMADR, meist 256 MB), ist ein Fenster in den Adressraum der Grafik: Ein Zugriff
  auf `E0000000 + x` wird über GTT-Eintrag `x ÷ 4096` auf die passende Seite im DSM
  umgelenkt. BAR0 (GTTMMADR, 4 MB) enthält in der unteren Hälfte die Register der Grafik und in
  der oberen ein Fenster auf die GTT selbst; nur darüber lassen sich ihre Einträge schreiben.

Beim Setzen eines Modus legt der GOP-Treiber das Bild ins DSM, trägt dessen Seiten ab
Grafikadresse 0 in die GTT ein und stellt die Anzeige-Ebene auf diese Grafikadresse, die
Zeilenlänge und das Pixelformat. Die Anzeige-Einheit liest das Bild dann bei jedem Bildaufbau
über dieselbe GTT. Ein Full-HD-Bild belegt 1920 × 1080 × 4 = 8 294 400 Bytes, also 2025 Seiten
und 2025 Einträge. Weil es bei Grafikadresse 0 beginnt, ist `FrameBufferBase` in jedem Modus der
Anfang der Aperture.

Das erklärt auch, warum Write-Combining so viel bringt. Jeder Schreibzugriff des Programms geht
durch die Aperture, wird dort übersetzt und landet im DSM. Ungepuffert geht jeder
8-Byte-Zugriff einzeln diesen Weg, das ergab rund 180 MB/s; mit Write-Combining kommen Bursts von
64 Byte an, 1,7 GB/s. Was in der Aperture hinter dem Bild liegt, hängt davon ab, worauf die
übrigen GTT-Einträge zeigen. Linux lässt unbenutzte Einträge auf eine einzige Platzhalterseite
zeigen; was die Firmware mit ihnen macht, ist nicht festgelegt.

Unter Linux lässt sich das nachprüfen: `lspci -v -s 00:02.0` sollte die beiden Speicherbereiche
zeigen, einen von 4 MB (BAR0) und die Aperture bei `e0000000`, als „prefetchable“ markiert und
damit für Write-Combining geeignet. Wo DSM und GSM liegen, steht in den Registern BDSM und BGSM
der Host-Bridge (Gerät 00:00.0, Offset B0h und B4h).

## Tastatur, Maus und Dateien

Die Tastatur liest das Programm über die Textkonsole der Firmware (`ReadKeyStroke`). Sie
liefert Zeichen und für Pfeile und Escape eigene Codes. `key_code` übersetzt beides in die
Scancodes der DOS-Edition, sodass `handle_key` aus `play.rs` unverändert bleibt. Eine Falle:
Die Firmware nimmt meist die amerikanische Tastaturbelegung an. Die Tasten + und - einer
deutschen Tastatur kommen dann als `]` und `/` an, weil sie dort liegen; beide regeln deshalb
ebenfalls die Lautstärke.

Die Maus kommt ebenfalls von der Firmware. UEFI kennt dafür zwei Protokolle: das
`EFI_SIMPLE_POINTER_PROTOCOL` für Mäuse und Touchpads, die Bewegungen melden, und das
`EFI_ABSOLUTE_POINTER_PROTOCOL` für Touchscreens und Touchpads, die Positionen melden. Das
Programm liest bis zu vier Geräte jeder Art, jedes über sein eigenes Protokoll. Was es
gefunden hat, steht im Log, mit der Auflösung jeder Maus in Zählern pro Millimeter (x, y,
Rad):

```
Pointer devices from the firmware: 1 relative (mouse), 0 absolute (touch)
Mice one by one, counts per mm 8/8/1 (x/y/wheel)
```

oder `No pointer device from the firmware yet (mouse, touchpad, touchscreen)`. Am Ende folgt
`Mouse: 3 clicks, largest step 41 counts.`, die größte Bewegung, die ein einzelner Aufruf
gemeldet hat.

Außerdem fasst die Firmware meist alle Geräte einer Art in einem Zeiger auf dem Handle der
Konsoleneingabe zusammen, auch Mäuse, die erst später eingesteckt werden. Den nimmt das
Programm nur, wenn beim Start kein Gerät ein eigenes Protokoll hat (`Mice through the combined
pointer`), denn er rechnet um: Bei EDK2 und bei Firmware, die darauf aufbaut, meldet er 65536
Zähler pro Millimeter und multipliziert jede Bewegung mit 65536 durch die Auflösung des Geräts.
Ein Zähler einer Maus mit der Auflösung 8 wird so zu 8192. Ab einer Auflösung von 1024 nimmt das
Programm deshalb eine solche Umrechnung an und macht sie rückgängig, als hätte das Gerät die
Auflösung 8; für das Rad ebenso.

`next_click` fragt die Geräte einmal pro Bild ab. Eine Bewegung um einen Zähler der Maus
verschiebt den Zeiger um ein Pixel des Bildschirms, wie bei Betriebssystemen ohne
Beschleunigung; bei Touchscreens deckt die Fläche den ganzen Bildschirm ab. Drückt man die
linke Taste (oder berührt den Schirm), geht die Stelle im Bild an `Vis::pointer`, genau wie in
der Web- und der Framebuffer-Fassung. Das bedient die Knöpfe oben (Pause, Stopp, Ansicht, 3D,
Farben, grob/fein, nur Ansicht), springt in der Order-Liste an eine Stelle und schließt die
Tabelle des Benchmarks. FILE und LOOP haben hier nichts zu tun, denn es gibt keinen Dateidialog,
und der Song wiederholt sich ohnehin. Das Mausrad regelt die Lautstärke wie + und −.

Einen Mauszeiger der Hardware hat GOP nicht. Das Programm zeichnet deshalb selbst einen Pfeil
(12 × 19 Pixel des Bildes, schwarz umrandet und weiß gefüllt), und zwar erst beim Schreiben in
den Framebuffer: `SHOWN` bleibt das Bild des Renderers ohne Pfeil. Bewegt sich der Zeiger,
markiert `cursor_rows` die Zeilen unter seiner alten und neuen Stelle als geändert, und
`show_row` legt den Pfeil beim Umrechnen über die Pixel. So kostet ein ruhender Zeiger nichts,
und der Renderer merkt von ihm nichts. Nach drei Sekunden ohne Bewegung verschwindet der Pfeil,
ebenso während der Benchmark misst.

Ob die Maus geht, hängt von der Firmware ab. Eine USB-Maus dürfte meist gehen, weil die Firmware
ihren USB-Treiber ohnehin für den Stick braucht. Das Touchpad eines heutigen Laptops hängt
dagegen meist an I²C, und dafür haben viele Firmwares keinen Treiber. Ganz ohne die Firmware
ginge es nur mit eigenen Treibern: für PS/2 (Ports 60h und 64h) wären das einige hundert
Zeilen, aber nur für PCs mit PS/2-Buchse, und der Tastaturtreiber der Firmware liest denselben
Controller. Für USB bräuchte es einen xHCI-Treiber mit Hubs und HID, einige tausend Zeilen, und
die Firmware verlöre dabei den Stick, auf den das Programm am Ende schreibt. Für das
I²C-Touchpad kämen Intels I²C-Controller und die ACPI-Tabellen des Geräts dazu.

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
OVMF, mit `-t 55000` so selten wie auf dem Haswell), `Stall`, Textkonsole, GOP mit beliebigen
Modi und Framebuffer oder nur `Blt`, Gerätepfad, ein Dateisystem auf einem Linux-Ordner, die
MTRR und die PAT als Tabellen und Seitentabellen um den Framebuffer (`-P`: mit einer 1-GB-Seite,
mit 2-MB- oder 4-KB-Seiten, oder fehlend). Nach jedem Leeren des Übersetzungspuffers prüft er,
ob der ganze Framebuffer Write-Combining hat, nichts außerhalb seiner 2-MB-Seiten, und ob jede
Adresse noch auf sich selbst abgebildet ist; am Ende, ob alles wieder so ist wie vorher. Mit
`-u` deckt wie auf dem Haswell ein MTRR den Framebuffer schon ab. Tasten kommen nach Fahrplan. Mit `-a` gibt es zusätzlich
einen HD-Audio-Controller mit Konfigurationsraum, Registern, Befehlsringen und einem kleinen
Codec (DAC 2 an Line-Out 3, wie QEMUs `hda-output`). Mit `-A` steht derselbe Controller da wie
auf dem MSI-Laptop: als Intel 7F50 auf 80:1F.3 mit Klasse 0401h und Registern oberhalb von 4 GB,
und davor auf 01:00.1 ein NVIDIA-Controller, dessen Codec nicht antwortet. Beide gibt es auch
als PCI I/O, und der Intel-Controller erreicht wie dort nur Speicher, den das Programm für ihn
freigegeben hat; alles andere gilt als gesperrt. Mit `-M` kommt eine Maus dazu, deren
Bewegungen, Tasten und Radschritte nach Fahrplan kommen, dazu wie bei EDK2 der umrechnende
gemeinsame Zeiger der Konsole; `-j` lässt die Maus nur über diesen kommen. Mit `-X` kommt
stattdessen ein Touchscreen.
`-S` erwartet Stille ab einem Zeitpunkt (ein Klick hat auf Pause geschaltet), `-C` den Pfeil im
letzten Bild an der Stelle, an die der Fahrplan ihn gebracht hat. Sein Ausgabestrom „spielt“ den Puffer in
Echtzeit ab, schreibt ihn auf Wunsch als WAV und zählt Blöcke, die zweimal unverändert
drankommen, also nicht rechtzeitig nachgemischt wurden. Der Testrahmen prüft das Bild
(Größe laut Meldungen, schwarzer Rand, gleichmäßig vergrößerte Pixel, nicht einfarbig), die MTRR
und den Ton (DAC auf Strom 1,
Line-Out an, gleiche Formate, genug Klang, kein Block doppelt), bei `-A` außerdem, dass der
NVIDIA-Controller zuerst versucht und der Intel-Controller genommen wurde, dass dessen Link
ohne dynamisches Clock-Gating aus dem Reset kam, dass kein DMA außerhalb der freigegebenen
Puffer lag und dass am Ende jede Freigabe zurückgegeben ist, mit Maus, dass jeder Druck auf die
Taste als Klick gezählt wurde und das Rad die Lautstärke in die richtige Richtung verstellt hat.
In der CI fährt die Maus in die Ecke, dann auf den Pausenknopf, klickt nach 1,5 Sekunden und
dreht das Rad zwei Schritte zurück, einmal über ihr eigenes Protokoll und einmal nur über den
gemeinsamen Zeiger; der Touchscreen tippt dasselbe in 320 × 200, vergrößert und nur mit `Blt`. Was er abspielt, korreliert mit dem nativen
Gleitkomma-Rendern des Songs zu 0,9995.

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
DOS-Edition läuft, damals noch mit der ersten Fassung (320 × 200, gerechnet wie unter DOS,
vier Blöcke, ohne Write-Combining). Gestartet über den „UEFI:“-Eintrag im Boot-Menü, spielte
das Programm auf Anhieb mit Ton:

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
Aus diesem Lauf stammen die acht Blöcke, das Nachsehen aus der Hauptschleife und das
Write-Combining der heutigen Fassung.

Die zweite Fassung, in Full HD, lief dort ebenfalls auf Anhieb, mit Ton und im Modus
1920 × 1080 (Modus 4 von 5). Das Write-Combining über ein MTRR scheiterte aber
(`Framebuffer uncached (MTRR 0 covers it)`), und so hing fast alles am Kopieren:

| Ansicht | Bilder/s | Zeichnen | Vergleich | Kopieren |
|---|---|---|---|---|
| Oszilloskop | 73,7 | 1,4 ms | 1,9 ms | 10,3 ms |
| Spektrum 2D | 84,5 | 3,2 ms | 1,9 ms | 6,7 ms |
| Spektrum 3D | 43,0 | 2,2 ms | 1,8 ms | 19,3 ms |
| Mandelbrot | 14,4 | 22,2 ms | 1,6 ms | 45,8 ms |
| Würfel | 26,3 | 10,7 ms | 1,7 ms | 25,5 ms |
| Voxel | 28,6 | 11,6 ms | 1,7 ms | 21,5 ms |
| See | 20,6 | 8,4 ms | 1,6 ms | 38,6 ms |
| Demoszene | 69,8 | 1,0 ms | 1,8 ms | 11,5 ms |

Gesamtwert 37,8. Ein vollständig geändertes Bild (8 MB) brauchte 45,8 ms, rund 180 MB/s; die
8-Byte-Schreibzugriffe von `rt_copy32` sind damit knapp anderthalbmal so schnell wie die
4-Byte-Zugriffe der ersten Fassung (125 MB/s), aber ungepuffert bleibt es langsam. Das Zeichnen
selbst wächst bei Würfel, Voxel und See mit dem 32-fachen an Pixeln nur auf das 6- bis 8-fache
(Würfel 10,7 statt 1,6 ms, See 8,4 statt 1,1 ms): Vieles im Renderer hängt an Spalten, Linien und Flächen, nicht an
jedem Pixel, und der Mandelbrot-Zoom hat ein festes Rechenbudget pro Bild.

Mit der dritten Fassung, Write-Combining über die Seitenattribute, meldete das Programm
`Framebuffer write-combining (page attributes, 8 MB)`, und das Kopieren schrumpfte auf ein
Zehntel:

| Ansicht | Bilder/s vorher | Bilder/s nachher | Kopieren vorher | Kopieren nachher |
|---|---|---|---|---|
| Oszilloskop | 73,7 | 260,9 | 10,3 ms | 0,4 ms |
| Spektrum 2D | 84,5 | 168,1 | 6,7 ms | 0,4 ms |
| Spektrum 3D | 43,0 | 178,0 | 19,3 ms | 1,6 ms |
| Mandelbrot | 14,4 | 34,3 | 45,8 ms | 4,9 ms |
| Würfel | 26,3 | 64,7 | 25,5 ms | 2,8 ms |
| Voxel | 28,6 | 61,1 | 21,5 ms | 2,6 ms |
| See | 20,6 | 81,0 | 38,6 ms | 3,1 ms |
| Demoszene | 69,8 | 242,2 | 11,5 ms | 1,2 ms |

Der Gesamtwert stieg von 37,8 auf 109,5. Ein vollständig geändertes Bild (8 MB) braucht jetzt
4,9 ms statt 45,8 ms, rund 1,7 GB/s. Beim normalen Abspielen laufen Oszilloskop, beide
Spektren, See und Demoszene mit den vollen 70 Bildern pro Sekunde, Würfel und Voxel mit gut
60, der Mandelbrot-Zoom mit 34. Was jetzt bremst, ist der Renderer selbst: 22,7 ms für den
Mandelbrot-Zoom, 12,0 ms für die Voxel, 10,8 ms für den Würfel; Vergleich und Kopie zusammen
kosten höchstens 6,5 ms.

## Auf dem MSI-Laptop

Der zweite echte PC war ein Laptop von 2025, ein MSI Vector 17 HX AI A2XW: Core Ultra 9 275HX
(Arrow Lake, 8 Performance- und 16 Effizienzkerne, bis 5,4 GHz), Chipsatz HM870, dazu eine
GeForce RTX 5080 Laptop GPU. Das Programm startete vom Stick, zeigte das Bild in Full HD (Modus 7
von 9; das Panel selbst hat 2560 × 1600) und lief flüssig, aber ohne Ton:

```
HD Audio at 01:00.1 (10DE:22E9): codecs 0001, codec 0 (0000:0000) does not answer;
Playing without sound.
Screen 1920 x 1080 (mode 7 of 9), picture 1920 x 1080 enlarged 1 times, framebuffer at 0000000070800000
Framebuffer write-combining (page attributes, 8 MB)
Stopped after 6587 blocks (timer event), timer event 491 times per second.
```

Unter Linux zeigt `lspci` auf diesem Laptop zwei Audio-Geräte:

```
01:00.1 Audio device [0403]: NVIDIA Corporation GB203 High Definition Audio Controller [10de:22e9] (rev a1)
80:1f.3 Multimedia audio controller [0401]: Intel Corporation 800 Series ACE (Audio Context Engine) [8086:7f50] (rev 10)
```

Das erste ist der Ton der Grafikkarte für HDMI und DisplayPort, mit Ausgängen, die ohnehin nur
digital sind; sein Codec antwortete nicht. Das zweite ist der Controller des Chipsatzes mit dem
Realtek-Codec an Lautsprechern und Kopfhörerbuchse. Den hatte der Treiber gar nicht versucht,
denn er suchte nur nach der PCI-Klasse 0403h („Audio device“). Seit Skylake hat Intels Controller
einen DSP für Mikrofone und Ähnliches; schaltet die Firmware ihn ein, meldet sich der Controller
als 0401h („Multimedia audio controller“). Seine HD-Audio-Register arbeiten trotzdem wie bisher,
und so behandelt ihn auch der gewöhnliche HD-Audio-Treiber von Linux.

Der Treiber nimmt deshalb jetzt auch Intel-Controller der Klasse 0401h und schreibt in die
Meldung, wenn einer einen DSP hat (`HD Audio at 80:1F.3 (8086:7F50, with DSP): …`). Für solche
Controller kommen drei Dinge dazu:

- **Eine Prüfung der Versionsnummer.** Ein HD-Audio-Controller meldet in seinen ersten Registern
  die Version 1.0 (`VMAJ`, `VMIN`). Andere DSPs von Intel mit derselben Klasse sprechen kein HD
  Audio; bei ihnen hört der Treiber auf, bevor er etwas schreibt.
- **Register oberhalb von 4 GB.** Bei Laptops dieser Jahre liegen die Register des Chipsatzes
  oft dort. Unter UEFI ist das jetzt erlaubt, wenn die Seitentabellen der Firmware die Adresse
  abbilden; unter DOS ohne Paging bleibt es unerreichbar.
- **Kein dynamisches Clock-Gating beim Reset.** Wie Linux schaltet der Treiber vor dem Reset des
  Links Bit 6 des Registers CGCTL im Konfigurationsraum aus (MISCBDCGE) und danach wieder ein.
  Linux macht das für alle Controller ab Skylake, damit sich die Codecs nach dem Reset melden.

Im zweiten Lauf kam der Treiber damit bis zum Intel-Controller: Seine Register waren
erreichbar, der Reset gelang, und in `STATESTS` meldete sich ein Codec auf Adresse 0. Aber
auch dieser Codec antwortete auf keinen Befehl, genau wie der der NVIDIA-Karte:

```
HD Audio at 01:00.1 (10DE:22E9): codecs 0001, codec 0 (0000:0000) does not answer;
HD Audio at 80:1F.3 (8086:7F50, with DSP): codecs 0001, codec 0 (0000:0000) does not answer;
Playing without sound.
```

Zwei verschiedene Controller mit demselben Fehler sprechen gegen den Codec und für etwas, das
beide teilen: den Weg vom Controller in den Arbeitsspeicher. Befehle holt der Controller per DMA
aus dem CORB und schreibt die Antworten per DMA in den RIRB. Neuere PCs sperren DMA aber schon
vor dem Betriebssystem („pre-boot DMA protection“, die Windows für seinen Kernel-DMA-Schutz
verlangt und die gerade bei Thunderbolt wichtig ist): Die Firmware schaltet die IOMMU ein (bei
Intel VT-d), und ein Gerät erreicht dann nur Speicher, den ein Treiber über das
PCI-I/O-Protokoll für dieses Gerät freigegeben hat. Die Puffer des Programms kamen bisher
einfach von `AllocatePages`. Auf dem Haswell von 2013 gab es diesen Schutz noch nicht, in QEMU
auch nicht.

Der Treiber holt die Puffer deshalb jetzt für jeden Controller beim PCI-I/O-Protokoll der
Firmware, gibt sie mit `Map` für ihn frei und gibt sie wieder zurück,
bevor er den nächsten Controller versucht, und am Ende. Die Meldung zeigt das mit
`DMA through PCI I/O`. Antwortet ein Codec trotzdem nicht, steht dahinter, wo die
Befehlsringe stehen: ob der Controller die Befehle geholt hat (`CORBRP`), ob Antworten kamen
(`RIRBWP`), Speicherfehler (`CORBSTS`, `RIRBSTS`) und der PCI-Status, in dem Bit 13 einen
abgewiesenen DMA-Zugriff des Controllers anzeigt.

Der Testrahmen stellt den Laptop mit `-A` nach, mit dieser Sperre. Ohne die Freigabe liefert
er dieselben Meldungen wie der Laptop im zweiten Lauf, mit ihr spielt er über den
Intel-Controller.

Im dritten Lauf spielte der Laptop mit Ton:

```
HD Audio at 01:00.1 (10DE:22E9): DMA through PCI I/O, codecs 0001, codec 0 (10DE:00AB) no analog output;
HD Audio at 80:1F.3 (8086:7F50, with DSP): DMA through PCI I/O, codecs 0001, codec 0 (10EC:0274), 44100 Hz, 21<02 17<02
Volume (keys + and -): amplifier of the codec
HD Audio, 8 blocks, a timer event polls the stream, 44100 Hz
```

Jetzt antwortet auch der Codec der NVIDIA-Karte; er hat nur digitale Ausgänge, also geht der
Treiber weiter. Das bestätigt die Erklärung: Beide Controller scheiterten vorher an der
DMA-Sperre, nicht an ihren Codecs. Am Intel-Controller hängt ein Realtek ALC274 (10EC:0274). Der
Treiber schaltet zwei Ausgänge an, die Pins 21h und 17h, beide am DAC 02h, und regelt die
Lautstärke mit dem Verstärker des Codecs. Zu hören war der Song aus den eingebauten
Lautsprechern, und die Tasten + und − änderten die Lautstärke. Einen eigenen Verstärker, den
erst der Treiber des Herstellers einschalten müsste, brauchen die Lautsprecher dieses Laptops
also nicht.

Der Benchmark erreicht einen Gesamtwert von 247,1 (im zweiten Lauf 252,4, im dritten 248,9),
mehr als das Doppelte des Haswell in Full HD (109,5):

| Ansicht | Haswell | Laptop | | Zeichnen Haswell | Zeichnen Laptop | Kopieren Haswell | Kopieren Laptop |
|---|---|---|---|---|---|---|---|
| Oszilloskop | 260,9 | 609,9 | ×2,3 | 1,4 ms | 0,6 ms | 0,4 ms | 0,1 ms |
| Spektrum 2D | 168,1 | 439,3 | ×2,6 | 3,5 ms | 1,3 ms | 0,4 ms | 0,1 ms |
| Spektrum 3D | 178,0 | 418,7 | ×2,4 | 2,2 ms | 1,0 ms | 1,6 ms | 0,6 ms |
| Mandelbrot | 34,3 | 72,0 | ×2,1 | 22,7 ms | 11,5 ms | 4,9 ms | 1,8 ms |
| Würfel | 64,7 | 141,1 | ×2,2 | 10,8 ms | 5,4 ms | 2,8 ms | 1,1 ms |
| Voxel | 61,1 | 124,4 | ×2,0 | 12,0 ms | 6,2 ms | 2,6 ms | 1,1 ms |
| See | 81,0 | 172,3 | ×2,1 | 7,6 ms | 3,9 ms | 3,1 ms | 1,2 ms |
| Demoszene | 242,2 | 569,9 | ×2,4 | 1,1 ms | 0,5 ms | 1,2 ms | 0,4 ms |

Der Renderer braucht auf dem Laptop etwa halb so lange. Das Kopieren in den Framebuffer, auch hier
mit Write-Combining über die Seitenattribute, ist schneller als das: Ein vollständig geändertes
Bild (8 MB) kostet 1,8 statt 4,9 ms, rund 4,6 GB/s statt 1,7 GB/s. Beim normalen Abspielen
laufen alle Ansichten mit den vollen 70 Bildern pro Sekunde, außer dem Mandelbrot-Zoom mit 66.
Die Zeile `CPU 3072 MHz` ist wie beim Haswell der Takt des Zeitstempelzählers, nicht der des
Kerns; wie schnell der Kern unter der Firmware wirklich lief, sagt der Benchmark nicht. Das
Timer-Event kam 491-mal pro Sekunde, fast so oft wie erbeten (alle 2 ms), beim Haswell
18-mal. Der Vergleich mit dem Pentium 133 und dem Haswell steht in
[PENTIUM.md](PENTIUM.md#ein-laptop-von-2025).

## Auf dem alten HP-Laptop

Der vierte echte PC war ein HP-Laptop von 2012 mit **Core i5-3210M** (Ivy Bridge, zwei Kerne mit
je zwei Threads, 2,5 GHz, im Turbo 3,1 GHz, 3 MB L3-Cache). Seine Firmware bot nur einen
Bildschirmmodus an, 1024 × 768; darin zeichnete das Programm, mit Write-Combining über die
Seitenattribute. Der Ton kam über den HD-Audio-Controller des Chipsatzes (8086:1E20) und einen
Codec von IDT (111D:7605), auch hier mit `DMA through PCI I/O`; das Timer-Event kam wie beim
Haswell nur 18-mal pro Sekunde:

```
HD Audio at 00:1B.0 (8086:1E20): DMA through PCI I/O, codecs 000B, codec 0 (111D:7605), 44100 Hz, 0A<13 0B<13 0D<13
Screen 1024 x 768 (mode 0 of 1), picture 1024 x 768 enlarged 1 times, framebuffer at 00000000C0000000
Framebuffer write-combining (page attributes, 4 MB)
Pointer devices from the firmware: 2 relative (mouse), 0 absolute (touch)
Stopped after 802 blocks (HD Audio), timer event 18 times per second.
Mouse: 2 clicks.
```

Die Maus ließ sich hier nicht benutzen, obwohl die Firmware zwei Geräte meldete und zwei Klicks
ankamen; auf dem Haswell ging sie. Die Fassung damals las die Mäuse über den gemeinsamen Zeiger
der Konsole und nahm seine Zähler eins zu eins. Rechnet er wie bei EDK2 auf 65536 Zähler pro
Millimeter um, springt der Pfeil schon bei der kleinsten Bewegung an den Rand. Seitdem liest das
Programm die Geräte einzeln und macht die Umrechnung rückgängig, wo sie doch nötig ist (siehe
[Tastatur, Maus und Dateien](#tastatur-maus-und-dateien)); im Testrahmen scheitert die alte
Fassung mit `-j` genau so.

Mit der neuen Fassung ging die Maus auf dem HP:

```
Pointer devices from the firmware: 1 relative (mouse), 0 absolute (touch)
Mice one by one, counts per mm 4/4/0 (x/y/wheel)
Mouse: 16 clicks, largest step 74 counts.
```

Das Gerät meldet 4 Zähler pro Millimeter und kein Rad. Die größte Bewegung eines Aufrufs waren
74 Zähler; über einen gemeinsamen Zeiger nach EDK2-Art wären daraus 74 × 65536 / 4, gut 1,2
Millionen geworden, und schon ein einzelner Zähler hätte 16384 bedeutet.

Beim ersten Lauf hing zusätzlich eine USB-Maus am Laptop; daher kamen die zwei Geräte. Mit ihr
sieht das Log so aus:

```
Pointer devices from the firmware: 2 relative (mouse), 0 absolute (touch)
Mice one by one, counts per mm 4/4/0, 8/8/0 (x/y/wheel)
Mouse: 6 clicks, largest step 116 counts.
```

Das Touchpad meldet 4 Zähler pro Millimeter, die USB-Maus 8. Ein Rad meldet die Firmware bei
keinem der beiden (Auflösung 0), und tatsächlich tut das Mausrad hier nichts. Auf dem Haswell
dagegen regelt es die Lautstärke; dessen Firmware liefert das Rad also mit.

Der Benchmark kam in 1024 × 768 auf 130,3, im zweiten Lauf auf 131,1. Mit den anderen Rechnern lässt sich das nicht direkt
vergleichen, weil sie in Full HD gemessen sind, mit 2,6-mal so vielen Pixeln. Unter DOS in
320 × 200 kam der HP auf 247,0, der Haswell dort auf 270,5 (mehr in
[PENTIUM.md](PENTIUM.md#ein-hp-laptop-von-2012-unter-dos)).

## Grenzen

* Write-Combining verändert Seitentabellen und PAT der Firmware (oder ein MTRR). Das Programm
  gibt alles am Ende zurück; bei einem Absturz bleibt es bis zum nächsten Neustart so. Für den
  Framebuffer schadet das nicht, und `/U` lässt es ganz weg. Fünfstufige Seitentabellen und
  Framebuffer über 64 MB übergeht der erste Weg.
* Secure Boot muss ausgeschaltet sein; das Programm ist nicht signiert.
* Stürzt das Programm ab, zeigt die Firmware ihre eigene Meldung und bleibt stehen. Anders als
  unter DOS hält dann niemand den HD-Audio-Strom an, und er wiederholt seinen Puffer.
* Register des HD-Audio-Controllers oberhalb von 4 GB nimmt der Treiber nur, wenn die
  Seitentabellen der Firmware sie abbilden (unter DOS gar nicht); sonst spielt das Programm ohne
  Ton.
* Ton nur über HD-Audio-Codecs. Bei Intel-Controllern mit DSP bleiben Mikrofone und
  SoundWire-Codecs außen vor, ebenso Lautsprecher, deren Verstärker ein eigener Treiber
  einschalten müsste.
* Nur x86-64. Die seltenen PCs mit 32-Bit-UEFI (manche Tablets) starten `BOOTX64.EFI` nicht.
