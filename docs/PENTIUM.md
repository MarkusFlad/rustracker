# Rust auf dem Pentium 133

## Wie die DOS-Edition doppelt so schnell wurde

Dieses Dokument erzählt, wie die DOS-Edition des Rustrackers auf einem echten Pentium 133 erst
lief, dann gemessen und dann Schritt für Schritt schneller wurde. Es beschreibt jede Runde mit
Messung, Vermutung, Änderung und Ergebnis und hält fest, was wir dabei über den Pentium, über
Messwerkzeuge und über das Optimieren gelernt haben. Auch die Irrtümer gehören dazu. Am Ende
steht ein Vergleich mit einem 17 Jahre jüngeren PC, einem Haswell von 2013, und mit zwei Laptops
von 2012 und 2025.

Wie die DOS-Edition technisch aufgebaut ist (Lader, Protected Mode, Sound Blaster, VGA), steht
in [DOS.md](DOS.md). Dieses Dokument setzt das nicht voraus, verweist aber an einigen Stellen
darauf.

![Bilder pro Sekunde im Benchmark, Runde für Runde](img/bench-fps.png)

**Das Ergebnis in Zahlen** (Bilder pro Sekunde auf dem Pentium 133):

| Ansicht | vorher | nachher | |
|---|---|---|---|
| Oszilloskop | 12,5 | 23,5 | +88 % |
| Spektrum 2D | 11,0 | 26,6 | ×2,4 |
| Spektrum 3D | 10,1 | 24,7 | ×2,4 |
| Mandelbrot | 0,59 | 0,94 | +59 % |
| Würfel | 1,65 | 4,92 | ×3,0 |
| Voxel | 2,97 | 3,86 | +30 % |
| See | 1,96 | 3,30 | +68 % |
| Demoszene | 17,2 | 42,9 | ×2,5 |
| **Gesamtwert** (geometrisches Mittel) | 4,38 | 8,89 | ×2,0 |

Das sind die Zahlen des Benchmarks, der nicht auf den Strahlrücklauf wartet. Beim normalen
Abspielen, das auf ihn wartet, stieg das Oszilloskop von 11,2 auf 20,2 Bilder pro Sekunde und
die Demoszene von 15,3 auf 33,0. Kein Teil des Programms ist dafür in Assembler neu geschrieben
worden. Die Änderungen stecken in der DOS-Schicht, im Mischer, in der Frage, was der Renderer
überhaupt zeichnen muss, und zuletzt in einigen inneren Schleifen des Renderers.

---

## 1. Ausgangslage

Der Rechner: ein Pentium 133 mit 96 MB RAM, einer Hercules Dynamite 128 (PCI, Grafikchip
Tseng ET6000, 2 MB Multibank-DRAM) und einem Sound Blaster 16, getestet unter MS-DOS 5.0 und im MS-DOS-Modus von Windows 98. Der Pentium hat
je 8 KB Cache für Befehle und Daten, dazu den Cache auf der Hauptplatine, und eine x87-FPU, aber
weder MMX noch SSE.

Das Programm: derselbe Rust-Code wie im Browser, also Replayer, FFT und Framebuffer-Renderer,
übersetzt für `i586-unknown-linux-gnu` und mit einer DOS-Schicht in Rust und Assembler
verbunden. Der Renderer zeichnet jedes Bild in ein Array mit 320 × 200 Pixeln zu je 32 Bit
(RGBA). Die DOS-Schicht rechnet es auf eine Palette mit 256 Farben um und kopiert es in den
Grafikspeicher. Der Ton entsteht im Interrupt des Sound Blasters.

### Vorgeschichte: der erste Start auf echter Hardware

Vor dem ersten Benchmark lief die DOS-Edition nur in DOSBox. Der erste Start auf dem Pentium
zeigte Fehler, die der Emulator nie gezeigt hatte:

- **Unter DOS 5.0 kein Ton und ein stehendes Bild.** Die Variable `BLASTER` passte nicht zur
  Einstellung der Karte, also kam nie ein Interrupt, und weil die Uhr der Anzeige an den
  Interrupts hängt, stand auch das Bild. Seitdem liest das Programm IRQ und DMA beim
  Sound Blaster 16 aus der Karte selbst und erklärt, was zu tun ist, wenn kein Interrupt kommt.
- **Das 3D-Spektrum bewegte sich nicht sichtbar.** Es zeichnet viele kurze Linien, und jede
  Linie wandelte ihre Endpunkte von Gleitkomma in ganze Zahlen um. Auf der x87-FPU ist das teuer
  (warum, steht in Runde 3). Seitdem rechnen die Linien unter DOS in Festkomma.
- **Eine Fläche des Würfels blieb schwarz.** Das Mandelbrot-Bild darauf wurde nie fertig, weil
  sein Rechenanteil pro Bild zu klein war. Seitdem rechnet es unter DOS in halber Auflösung.
- **Beim Umschalten auf den See fror alles ein,** bis auf den Ton. Der Aufbau der Landschaft
  brauchte rund 600 Millionen Befehle in einem einzigen Bild. Seitdem berechnet er die
  Uferfunktionen nur einmal pro Zelle, und ein Wachhund im Interrupt meldet, wenn die
  Hauptschleife 30 Sekunden lang kein Bild fertig bekommt.

Danach liefen alle Ansichten, aber eben nicht flüssig: „Oszi ruckelt und Spektrum 2D ruckeln
leicht“, „die Laufschrift ist im Emulator flüssiger“. Mit solchen Eindrücken lässt sich nicht
gut optimieren. Man weiß weder, wo die Zeit bleibt, noch, ob eine Änderung etwas gebracht hat.

Zwei Optimierungen aus dieser Zeit beruhten auf Messungen mit callgrind im Linux-Testrahmen
(siehe unten): Das Oszilloskop zeichnet unter DOS höchstens einen Kurvenpunkt pro Pixelspalte
(rund 25 % weniger Befehle), und die Demoszene rechnet in ihren inneren Schleifen mit Tabellen
und ganzen Zahlen (rund 28 % weniger, bei voller Auflösung). Wie viel das auf dem Pentium
brachte, war unbekannt.

---

## 2. Die Werkzeuge

### Der Benchmark

Der Benchmark (`src/vis_bench.rs`) gehört zum gemeinsamen Renderer und läuft in allen
Editionen. Unter DOS startet ihn `RTRACK /B` oder die Taste B. Er zeigt jede Szene
15 Sekunden lang, mit dem Song von Anfang an: Oszilloskop, Spektrum 2D und 3D, Mandelbrot,
Würfel, Voxel, See und Demoszene. Danach erscheint eine Tabelle, die auch in `BENCH.TXT` steht.

Ein paar Entscheidungen machen ihn aussagekräftiger als eine einfache Bildzählung:

- **Das erste Bild jeder Szene zählt nicht mit,** sondern steht in einer eigenen Spalte
  (**1ST**). Es enthält den Aufbau der Ansicht, beim See zum Beispiel über 300 ms, und würde
  den Durchschnitt verfälschen.
- **MIN** ist die langsamste volle Sekunde. Ein Durchschnitt kann Ruckler verdecken.
- **Unter DOS wartet der Benchmark nicht auf den Strahlrücklauf.** Sonst stünde bei jeder
  schnellen Ansicht „70“, und man sähe nicht, wie viel Luft noch ist.
- **Der Gesamtwert ist das geometrische Mittel** der Bildraten. Beim arithmetischen Mittel
  würde die Demoszene mit 40 Bildern pro Sekunde alles bestimmen, und eine Verdopplung beim
  Mandelbrot-Zoom von 0,6 auf 1,2 fiele kaum auf. Im geometrischen Mittel zählt jede
  Verdopplung gleich viel, egal bei welcher Ansicht.
- **Die Zeit kommt vom Sound Blaster:** aus der Zahl der Interrupts und dem Stand des
  DMA-Zählers. Das ist die einzige genaue Uhr, die das Programm ohnehin hat.

### Die Aufschlüsselung mit RDTSC

Eine Bildrate sagt, *dass* etwas langsam ist, aber nicht, *was*. Dafür gibt es unter DOS eine
zweite Tabelle. Der Pentium hat als erster x86-Prozessor einen Zeitstempelzähler: Der Befehl
`RDTSC` liefert die Zahl der Takte seit dem Einschalten. `dos/rt.asm` prüft über `CPUID`, ob es
ihn gibt (auf 386 und 486 fehlt er), und liest ihn als Gleitkommazahl:

```nasm
rt_tsc:                         ; () -> CPU clock cycles since reset, as a double (in st0)
    rdtsc
    push edx
    push eax
    fild qword [esp]
    add esp, 8
    ret
```

Die Hauptschleife liest den Zähler zwischen den Stufen jedes Bildes und summiert pro Szene:

| Spalte | Stufe |
|---|---|
| IN | Audiodaten des letzten Blocks in den Renderer übernehmen, bei Spektrum, Würfel und See mit FFT |
| DRAW | der Rust-Renderer |
| PAL | Palette wählen (alle acht Bilder) und das Bild auf Palettenindizes umrechnen |
| VGA | Palette schreiben und das Bild in den Grafikspeicher kopieren |
| SND% | Anteil der Zeit im Sound-Interrupt; der Interrupt zählt seine Takte selbst |
| 70HZ | geschätzte Bildrate mit Warten auf den Strahlrücklauf |

Die Taktfrequenz misst das Programm selbst: Takte geteilt durch Abspielzeit über den ganzen
Benchmark. Bei jedem Lauf kam „134 MHz“ heraus. Das war gleichzeitig die Kontrolle, dass die
Messung stimmt.

Die Spalte 70HZ beruht auf einer einfachen Überlegung. Wer auf den Strahlrücklauf wartet,
beginnt jedes Bild direkt nach einem Rücklauf. Ein Bild, das t Millisekunden rechnet, dauert
dann aufgerundet ein Vielfaches von 1/70 s (14,3 ms): 15 ms Rechenzeit werden zu 28,6 ms. Diese
Rundung rechnet das Programm für jedes gemessene Bild nach.

Eine Feinheit: Der Interrupt kommt, wann er will, also mitten in irgendeiner Stufe. Seine Zeit
steckt deshalb anteilig in IN, DRAW, PAL und VGA. Wer wissen will, wie lange der Renderer
*ohne* Ton braucht, multipliziert DRAW mit (1 − SND%). So entstand auch die zweite Grafik
weiter unten.

### callgrind im Testrahmen

Der Linux-Testrahmen (`dos/selftest.asm`) lässt denselben Rust-Code als 32-Bit-Linux-Programm
laufen, ohne Hardware: Der Interrupt wird simuliert, Port-Zugriffe tun nichts. Mit Valgrind
(`--tool=callgrind`) zählt er die Befehle jeder Funktion. Das ist schnell, wiederholbar und
geht ohne den Pentium. Es hat aber zwei Haken, die wir erst durch die Messungen auf dem echten
Rechner richtig verstanden haben:

1. **Der Testrahmen zeichnet 70 Bilder pro Sekunde,** der Pentium nur 12. Der Ton kostet pro
   Sekunde gleich viel, egal wie viele Bilder gezeichnet werden. Im Testrahmen machte das
   Mischen deshalb nur 10 % der Befehle aus. Auf die 12 Bilder pro Sekunde des Pentium
   umgerechnet wären es rund 47 % gewesen, ziemlich genau die gemessenen 42 %. callgrind hatte
   nicht falsch gezählt; die Anteile hingen von der Bildrate des Testrahmens ab.
2. **Befehle sind keine Takte.** Ein Befehl, der den Rundungsmodus der FPU umschaltet, zählt
   für callgrind so viel wie eine Addition. Ein Schreibzugriff, der am Cache vorbeigeht, auch.
   Runde 3 und 4 zeigen, wie weit das auseinanderliegen kann.

Kurz gesagt: Der Testrahmen sagt zuverlässig, *was* sich durch eine Änderung ändert, aber nicht,
*wie teuer* es auf dem Pentium ist.

### Ein Kostenmodell für den Pentium

Den zweiten Haken lindert seit Runde 6 ein kleines Skript, `tools/p5cost.py`. Es liest ein
callgrind-Profil, das mit `--dump-instr=yes` die Zahl der Ausführungen *jedes einzelnen Befehls*
festhält, schlägt im übersetzten Programm nach, welcher Befehl an jeder Adresse steht, und
gewichtet ihn mit seiner Dauer auf dem Pentium: `FDIV` 39 Takte, `IDIV` 46, Ganzzahl-`IMUL` 9,
`FLDCW` 8, `FISTP` 6, alles andere 1. Paarung, Wartezeiten und Cache-Fehlgriffe kennt es nicht.
Es ist also grob, zeigt aber, *wo* die langsamen Befehle stecken, und das pro Funktion.

Wie grob, zeigte der Vergleich mit den echten Messungen (Messung 4):

| Ansicht | Modell | Pentium 133 |
|---|---|---|
| Würfel | 336 ms | 374 ms |
| Spektrum 3D | 87 ms | 62 ms |
| Mandelbrot | 885 ms | 1157 ms |

Beim Würfel liegt es erstaunlich nah. Beim 3D-Spektrum schätzt es zu hoch, vermutlich weil dort
viele billige Befehle paarweise laufen. Beim Mandelbrot schätzt es zu niedrig, vermutlich wegen
der Cache-Fehlgriffe beim Rechnen. Für die Frage „wohin geht die Zeit, und was ändert sich?“
reicht das; das letzte Wort hat der Pentium.

---

## 3. Die Runden

Jede Runde begann mit einem Benchmark auf dem Pentium (nur Runde 6 mit dem Kostenmodell) und
endete mit einer Änderung, die der nächste Benchmark überprüfte. Die vollständigen Tabellen stehen im [Anhang](#anhang-die-messungen).

![Wohin die Zeit eines Bildes ging](img/bench-ms.png)

### Runde 1: Der Ton kostet 42 %

**Messung.** 12,5 Bilder pro Sekunde beim Oszilloskop, 11,0 beim Spektrum 2D, 17,2 bei der
Demoszene, Gesamtwert 4,38. Das Oszilloskop brauchte rund 80 ms pro Bild:

| | ms pro Bild (Oszilloskop) | Anteil |
|---|---|---|
| Sound-Interrupt | ~34 | 42 % |
| Renderer (ohne Interrupt) | ~33 | 41 % |
| Palette und Umrechnung | ~9 | 11 % |
| Audiodaten | ~3 | 4 % |
| VGA-Kopie | ~1,4 | 2 % |

**Die Überraschung.** Vor der Messung hatte ich geschätzt, das Mischen von vier Kanälen koste
„ein paar Prozent“. Daraus hatte ich sogar geschlossen, dass eine Gravis Ultrasound, die in
Hardware mischt, kaum etwas bringen würde. Beides war falsch. Der Sound-Interrupt brauchte 42 %
der Rechenzeit, und zwar in jeder Ansicht. Rechnet man nach, sind das rund 1300 Takte für
jeden Stereo-Frame bei 44 100 Frames pro Sekunde.

**Die zweite Auffälligkeit.** Bei Spektrum, Würfel und See brauchte die Übernahme der
Audiodaten rund 30 ms statt 6 ms. Das ist die FFT über 4096 Werte, die dort jedes zweite Mal
läuft. Im Testrahmen brauchte eine FFT rund 1,3 Millionen Befehle, gut 50 pro Butterfly.

**Was keine Rolle spielte:** die Kopie des ganzen Bildes in den Grafikspeicher mit 2,4 ms samt
Interrupt, also rund 1,4 ms ohne. Das sind grob 45 MB/s, ein Drittel dessen, was der PCI-Bus mit
32 Bit und 33 MHz theoretisch schafft. Die Hercules Dynamite 128 mit dem ET6000 von Tseng galt
schon 1996 als besonders schnelle Karte für DOS-Grafik. Die Idee, nur geänderte Teile zur Karte
zu schicken, war damit vom Tisch, bevor sie umgesetzt war.

**Änderung.**
- Der Sound Blaster 16 spielt mit 22 050 statt 44 100 Hz. Das halbiert die Arbeit des
  Mischers. Klanglich ist der Unterschied bei MOD-Dateien gering: Ihre Samples haben selten mehr
  als 16 kHz Abtastrate, und Frequenzen über 11 kHz kommen in ihnen kaum vor. 44,1 kHz gibt es
  weiter mit `/H`.
- Bei 22 kHz reicht eine FFT über 2048 Werte. Sie umfasst dieselben 93 ms Musik wie 4096 Werte
  bei 44,1 kHz und hat dieselbe Auflösung von 10,8 Hz pro Wert, kostet aber weniger als die
  Hälfte (N·log N: 2048·11 statt 4096·12). Weil der Renderer die Werte einer FFT über 4096 Punkte
  erwartet, verteilt die DOS-Schicht die 1025 Werte auf 2049 und interpoliert dazwischen. So
  musste am Renderer nichts geändert werden.
- Sichtbare Nebenwirkungen: Das Oszilloskop zeigt einen doppelt so langen Ausschnitt, weil es
  eine feste Zahl von Samples zeigt, und das Spektrum endet bei 11 statt 20 kHz.

**Ergebnis (Messung 2).** Oszilloskop 16,7 (+34 %), Spektrum 2D 19,1 (+74 %), Demoszene 27,0
(+57 %), Gesamtwert 6,15 (+40 %). Der Ton brauchte noch 21 %, die Übernahme der Audiodaten bei
den Spektrum-Ansichten noch 11 statt 30 ms.

**Erkenntnis.** Der Gewinn war größer als geschätzt, und zwar überall, auch beim Renderer.
Der Grund: Die Zeit des Interrupts steckt in allen Stufen. Wird der Interrupt kürzer, wird
jede Stufe kürzer, nicht nur „der Ton“. Eine Optimierung am Interrupt wirkt wie eine
schnellere CPU für den Rest des Programms.

### Runde 2: Der Renderer zeichnet zu viel

**Messung.** Jetzt war der Renderer der größte Posten: rund 35 ms von 60 beim Oszilloskop. Der
Testrahmen zeigte, wohin seine Befehle gingen. Rund 15 % gingen in Knopfleiste und Seitenleiste
mit Order-Liste und Pattern-Zeilen, gut 10 % ins Löschen des ganzen Bildes. Beides
wurde in jedem Bild neu gezeichnet, obwohl sich die Knopfleiste fast nie ändert und die
Pattern-Zeilen nur achtmal pro Sekunde.

**Änderung.** Der Renderer merkt sich, was er im letzten Bild gezeichnet hat, und zeichnet nur
noch, was sich geändert hat:

- **Die Ansicht** wird in jedem Bild gelöscht und neu gezeichnet, aber nicht mehr das ganze
  Bild.
- **Die Knopfleiste** hat einen Schlüssel aus allem, wovon sie abhängt: Wiedergabe, Ansicht,
  3D, Auflösung, Loop, Vollbild, Bildgröße und Schriftgröße. Ist er gleich, bleiben ihre Pixel
  vom letzten Bild stehen.
- **Die Seitenleiste** hat zwei Schlüssel. Titel und Order-Liste ändern sich nur bei einer neuen
  Position oder einem neuen Song. Statuszeile und Pattern-Zeilen ändern sich mit jeder Zeile und
  werden dann allein neu gezeichnet, in denselben Schritten wie beim vollständigen Zeichnen.
- **Der Renderer meldet die geänderten Bereiche** (`vis_dirty_rect`). Die DOS-Schicht rechnet
  nur sie auf die Palette um und kopiert nur sie in den Grafikspeicher. Ändert sich die Palette,
  wird alles umgerechnet, weil dann jeder Index anders sein kann.

Solche Zwischenspeicher sind eine klassische Quelle für Fehler: Reste alter Bilder, eine
Statuszeile, die nicht mitläuft. Deshalb gibt es zwei Prüfungen. Der Rust-Test
`cached_frames_match_full_redraws` lässt zwei Renderer nebeneinander laufen, einen mit und einen
ohne Zwischenspeicher. Er geht mit ihnen durch alle Ansichten, zwei Bildgrößen, Tastendrücke,
Vollbild und Benchmark und vergleicht jedes Bild Pixel für Pixel. Der Testrahmen prüft auf
Wunsch bei jedem Bild, dass die teilweise Umrechnung genau dasselbe ergibt wie eine
vollständige. Beides läuft in der CI. Die Referenzbilder des Browsers blieben dabei bitgleich.

**Ergebnis (Messung 3).** Oszilloskop 19,2 (+15 %), Spektrum 2D 23,1 (+21 %), Demoszene 36,7
(+36 %), Gesamtwert 6,77. Die langsamen Ansichten blieben fast gleich: Bei ihnen kostet die
Ansicht selbst so viel, dass Leiste und Tabelle nicht ins Gewicht fallen.

**Erkenntnis.** Die schnellste Arbeit ist die, die gar nicht gemacht wird. Und: Ohne
automatische Prüfung hätten wir uns an diese Änderung kaum herangetraut.

### Runde 3: Warum der Pentium beim Umwandeln stolpert

**Messung.** Der Ton brauchte immer noch ein Fünftel der Rechenzeit. Pro Stereo-Frame waren das
rund 1250 Takte, genauso viele wie vorher: 22 kHz hatten die Zahl der Frames halbiert, nicht
ihre Kosten.

**Vermutung.** Der Mischer rechnete wie im Browser mit Gleitkomma. Für jedes Sample jedes Kanals
macht er:

1. die Position (eine `f64`-Zahl) in einen Index umwandeln,
2. zwei Sample-Bytes laden und linear interpolieren,
3. mit der Lautstärke multiplizieren und in die Summe einrechnen.

Am Ende des Blocks wandelt die DOS-Schicht jede Summe in einen 16-Bit-Wert um. Multiplikation
und Addition sind auf der FPU des Pentium schnell. Teuer ist die Umwandlung in eine ganze Zahl,
also Schritt 1 und das Ende. Rust schreibt dafür `as`, und `as` schneidet ab, während die x87-FPU
von sich aus rundet. Der Compiler muss deshalb den Rundungsmodus umschalten, umwandeln und
zurückschalten, und weil Rusts `as` bei zu großen Werten sättigt, kommen noch Vergleiche dazu.
Im übersetzten Programm sieht das so aus:

```
fldcw   0x4c(%esp)      ; Rundungsmodus: abschneiden
fistpll 0xe0(%esp)      ; umwandeln (64 Bit)
fldcw   0x1c(%esp)      ; Rundungsmodus zurück
...                     ; Vergleiche für die Sättigung
```

`FLDCW` ist auf dem Pentium langsam und bremst die folgenden FPU-Befehle aus. Zusammen mit den
Vergleichen kostet eine Umwandlung grob geschätzt einige Dutzend Takte. Das Gleiche hatte schon das 3D-Spektrum gebremst (siehe
Vorgeschichte).

**Änderung.** Nur für DOS (`#[cfg(dos)]`) gibt es einen zweiten Mischer, der in ganzen Zahlen
rechnet (`Player::render_int`): die Position als ganze Zahl plus 32-Bit-Bruchteil, die
Lautstärke in 1/32768, das Panorama in 1/4096, die Summe in 32 Bit. Die innere Schleife:

```rust
let smp = (a << 8) + (((b - a) * (fr >> 16) as i32) >> 8); // interpolieren
let v = smp * g >> 15;                                     // Lautstärke
*o += v * gl >> 12;                                        // links
*((o as usize + 4) as *mut i32) += v * gr >> 12;           // rechts
let nf = fr + sf;                     // Position weiter; der Überlauf des
ip += si + if nf < fr { 1 } else { 0 }; // Bruchteils ist der Übertrag
fr = nf;
```

Die Schritte sind dieselben wie beim Gleitkomma-Mischer: lineare Interpolation, Loops, die
Lautstärkerampe von 2 % pro Sample (in Festkomma `(target - g) * 41 >> 11`). Umgewandelt wird
nur noch einmal pro Tick und Kanal, wenn der Zustand aus den Gleitkommazahlen des Replayers
geladen und am Ende zurückgeschrieben wird. Effekte und Sequencer bleiben damit unverändert.
Die DOS-Schicht begrenzt die Summen nur noch auf 16 Bit, ganz ohne FPU.

Damit der neue Mischer nicht anders klingt, lässt der Testrahmen beide nebeneinander laufen
(Ansicht 10) und vergleicht sie. Über 60 Sekunden liegt der Unterschied bei vier Songs 50 bis
54 dB unter dem Signal. Das ist weniger als das Rauschen der 8-Bit-Samples selbst, die nur gut
48 dB Dynamik haben. Wäre die Tonhöhe auch nur minimal falsch, liefen die beiden Mischer über
eine Minute auseinander, und der Abstand bräche ein. Auch dieser Vergleich läuft in der CI.

**Ergebnis (Messung 4).** Der Ton fiel von 21 auf 12 %, pro Stereo-Frame von rund 1250 auf rund
730 Takte. Alle Ansichten wurden 10 bis 19 %
schneller, auch die langsamen: Oszilloskop 21,3, Spektrum 2D 26,7, Demoszene 41,6, Mandelbrot
0,86, Gesamtwert 7,69. Im Testrahmen waren es nur 24 % weniger Befehle für das Mischen, auf dem
Pentium aber 42 % weniger Zeit. Den Unterschied machen die weggefallenen Umschaltungen des
Rundungsmodus, die callgrind nicht als teuer erkennt.

**Erkenntnis.** Auf dem Pentium ist nicht Gleitkomma an sich langsam, sondern der Übergang
zwischen Gleitkomma und ganzen Zahlen. Wer ihn aus der inneren Schleife bekommt, gewinnt.

### Runde 4 und 5: Mode X, ein Lehrstück

**Messung.** Die Spalte 70HZ zeigte jetzt deutlich, was das Warten auf den Strahlrücklauf
kostet. Bei der Demoszene kamen beim normalen Abspielen nur 32,8 statt 41,6 Bilder pro Sekunde
an (21 % weniger), beim Oszilloskop 18,2 statt 21,3 (15 % weniger). Je schneller die Bilder
werden, desto mehr fällt die Rundung auf ganze 1/70 s ins Gewicht.

**Die Idee.** Der „Mode X“ der VGA, mit dem Demos und Spiele der 90er gearbeitet haben, hat
mehrere Bildseiten. Drei Register machen aus den 256 KB Grafikspeicher vier Ebenen. Man
zeichnet in eine unsichtbare Seite und stellt dann nur die Startadresse der Anzeige um; die
Karte übernimmt sie beim nächsten Strahlrücklauf. Es gibt kein Warten und kein Zerreißen, und
die Bildzeiten werden gleichmäßiger, was der Laufschrift helfen sollte. Das Programm bekam drei
Seiten bei 0, 16 KB und 32 KB. Weil sich so nur das obere Byte der Startadresse ändert, kann die
Karte keine halb geschriebene Adresse übernehmen.

Im Mode X liegt Pixel (x, y) in Ebene x mod 4. Der erste Versuch sortierte die Pixel deshalb
schon bei der Umrechnung auf die Palette nach Ebenen: Pixel x ging an Stelle
(x mod 4) · 16000 + 80 · y + x/4. Dann hätte jede Ebene in einem Stück kopiert werden können.

**Ergebnis (Messung 5): langsamer.** Oszilloskop 17,2 statt 21,3, Demoszene 27,8 statt 41,6. Die
Aufschlüsselung zeigte sofort, woran es lag. Die Umrechnung auf die Palette brauchte in *allen*
Ansichten rund 9 ms mehr, fast genau doppelt so viel wie vorher, und das Kopieren 2 ms mehr.

**Warum.** Der Daten-Cache des Pentium nimmt beim Schreiben keine neuen Daten auf: Ein
Schreibzugriff auf eine Adresse, die nicht schon im Cache ist, geht direkt nach außen. Bei der
fortlaufenden Ablage landen aufeinanderfolgende Bytes nebeneinander, das schafft der Rest des
Speichersystems gut. Bei der sortierten Ablage ging jedes Byte abwechselnd in einen von vier
Bereichen, die 16 KB auseinanderliegen. Das kostete auf dem Pentium grob 20 bis 30 Takte mehr
pro Pixel. Auf einem modernen Rechner mit großen Caches, die auch beim Schreiben laden, wäre das
kaum aufgefallen. Der Testrahmen zählte praktisch dieselbe Zahl von Befehlen.

**Korrektur.** Die Umrechnung schreibt wieder fortlaufend. Erst beim Kopieren fasst
`gather_plane` je vier Pixel einer Ebene, die im Puffer vier Bytes auseinanderliegen, zu einem
32-Bit-Zugriff zusammen:

```rust
let b0 = *(src as *const u8) as u32;
let b1 = *((src + 4) as *const u8) as u32;
let b2 = *((src + 8) as *const u8) as u32;
let b3 = *((src + 12) as *const u8) as u32;
*((dst + i * 4) as *mut u32) = b0 | (b1 << 8) | (b2 << 16) | (b3 << 24);
```

Gelesen wird so verstreut, aber Lesezugriffe nimmt der Cache auf. Der Testrahmen prüft seitdem
bei jedem Bild, dass jedes Pixel in der richtigen Ebene an der richtigen Stelle landet.

**Ergebnis (Messung 6).** Die Umrechnung war wieder so schnell wie vorher (8 ms). Das Kopieren
kostete aber 5,5 bis 6 ms statt rund 1 ms im Modus 13h. Im Modus 13h werden nur die geänderten
Bereiche kopiert, im Mode X braucht jede der drei Seiten das ganze Bild, und das Zusammenfassen
kostet zusätzlich. Unterm Strich:

| beim Abspielen | Modus 13h | Mode X |
|---|---|---|
| Oszilloskop | 18,2 | 19,0 |
| Demoszene | 32,8 | 33,8 |

Drei bis vier Prozent mehr, und im Bild war kein Unterschied zu sehen. Störungen gab es in
keinem der beiden Modi, auch das befürchtete Zerreißen im Modus 13h nicht. Deshalb ist
Modus 13h wieder der Standard, und der Mode X ist die Option `/X`, interessant zum Vergleichen.

**Erkenntnis.** Ein Trick, der in jedem Buch steht, muss sich auf der eigenen Hardware nicht
lohnen. Ob er sich lohnt, hängt hier an einer schnellen PCI-Karte (dem ET6000), die das Kopieren billig
macht, und an einem Cache, der beim Schreiben nicht lädt. Ohne die Aufschlüsselung hätten wir
nur gesehen, *dass* es langsamer wurde. Mit ihr war in Minuten klar, *warum*.

### Runde 6: Der Würfel und der Quake-Trick

**Die Frage.** Würde der „Fast inverse square root“ aus Quake III beim Drehen des Würfels helfen?
Nein: Das Drehen braucht keine Wurzel, und die einzige Wurzel normiert die Normale einer
sichtbaren Seite für das Licht, höchstens dreimal pro Bild. Aber wo bleiben dann die rund 350 ms,
die ein Bild des Würfels kostet? Meine Vermutung war das Füllen der Seiten mit zwei Divisionen
pro Pixel, und dagegen gibt es einen Trick aus Quake 1.

**Messung.** Diese Runde begann ausnahmsweise nicht auf dem Pentium, sondern mit dem
Kostenmodell (siehe oben). Für den Würfel ergab es 336 ms pro Bild, aufgeteilt so:

| Teil | Anteil | warum teuer |
|---|---|---|
| Mandelbrot-Bild auf seine Seite kopieren (`mb_blit`) | 29 % | pro Pixel 24 Ganzzahl-Multiplikationen und 12 `FLDCW` |
| Seiten füllen (`tri`) | 20 % | zwei `FDIV` pro Pixel, dazu Umwandlungen |
| 3D-Spektrum auf seiner Seite (`draw_spec3`) | 18 % | rund 15.000 Linienstücke mit je zwei `IDIV` und mehreren Umwandlungen |
| Mandelbrot rechnen (`mb_work`) | 16 % | der feste Rechenanteil pro Bild, gewollt |

Der berühmte Trick hätte also höchstens ein Fünftel gebracht. Teurer war das Kopieren des
Mandelbrot-Bilds, an das niemand gedacht hatte: 128 × 128 Pixel, jeder bilinear aus vier
Nachbarn gemischt, mit drei Aufrufen von `mix` zu je sechs Multiplikationen. Eine
Ganzzahl-Multiplikation kostet auf dem Pentium 9 Takte und lässt sich nicht paaren.

**Änderungen.** Drei Stellen, dazu zwei Hilfsmittel, die überall helfen:

- **Runden ohne `FLDCW`** (`math::round_i32`): Addiert man 1,5 · 2^52 zu einer Gleitkommazahl,
  landet ihr gerundeter ganzzahliger Teil in den unteren Bits; die liest man einfach als ganze
  Zahl. Das kostet eine Addition und einen Speicherzugriff statt zweier Umschaltungen des
  Rundungsmodus, ein Klassiker aus den Spielen der 90er. Der Testrahmen prüft ihn auf der x87-FPU.
- **Farben gepackt mischen** (`gfx::mix`, `dim`, `bilinear`): Rot und Blau stehen in einem
  32-Bit-Wert 16 Bit auseinander. Multipliziert man beide gleichzeitig mit einem Gewicht bis
  256, laufen die Produkte nicht ineinander. `mix` braucht so 4 statt 6 Multiplikationen und
  `dim` 2 statt 3, mit bitgenau denselben Ergebnissen. `bilinear` mischt vier Farben mit vier
  Gewichten in 9 statt 18 Multiplikationen; das Ergebnis weicht durch die Rundung um höchstens
  zwei Stufen ab.
- **Seiten füllen wie Quake 1** (`fill_face`, `fill_span`): Jede Seite wird Zeile für Zeile
  gefüllt. u/z, v/z und 1/z laufen linear mit, geteilt wird nur alle 16 Pixel, dazwischen laufen
  u und v in Festkomma. Die Division für die nächsten 16 Pixel steht im Code *vor* der Schleife,
  die die aktuellen zeichnet. Im übersetzten Programm sieht man, dass das klappt: Nach dem
  `fdiv` folgt eine Schleife ganz ohne FPU-Befehle, der Pentium rechnet die Division also
  nebenher. Die Helligkeit kommt aus Tabellen statt aus Multiplikationen. Bei Seiten, die fast
  parallel zur Blickrichtung stehen, war der Fehler auf 16 Pixeln zuerst deutlich (über
  20 Texel); seitdem werden dort die Abschnitte kürzer (`span_shift`).
- **Mandelbrot kopieren in Festkomma** (`mb_blit`): Die Position im Puffer rückt von Pixel zu
  Pixel um denselben Betrag weiter, also läuft sie in 16.16-Festkomma. Keine Umwandlung pro
  Pixel mehr, `bilinear` statt dreimal `mix`, und sind alle vier Nachbarn gleich (im Inneren der
  Menge), entfällt das Mischen ganz.
- **3D-Spektrum in Festkomma** (`horizon_row`, `horizon_seg`, nur DOS): Jeder Punkt wird einmal
  mit `round_i32` umgewandelt, die Bänder werden weitergezählt, und die Schrittweite eines
  Linienstücks kommt aus einer Tabelle der Kehrwerte statt aus zwei Divisionen.

**Prüfungen.** Ein neuer Test vergleicht die Quake-Füllung mit dem alten, exakten Verfahren:
90 Stellungen und Größen, 4,3 Millionen Pixel. Abgedeckt werden genau dieselben Pixel, und nur
85 zeigen einen Texel, der weiter als einen Pixel danebenliegt. Die Referenzbilder der
Framebuffer-Edition änderten sich nur beim Würfel (1,9 % der Pixel, fast alle in den feinen
Streifen des Spektrums) und beim Mandelbrot (höchstens 3 von 255 Stufen). Alle anderen blieben
bitgenau gleich, auch die vielen Stellen, die `mix` und `dim` benutzen.

**Ergebnis (Messung 7).** Der Würfel stieg von 2,67 auf 4,92 Bilder pro Sekunde (+84 %), seine
Zeit pro Bild fiel von 374 auf 203 ms. Das 3D-Spektrum stieg von 16,2 auf 24,7 (+52 %), der
Mandelbrot-Zoom von 0,86 auf 0,94 (+9 %). Auch Oszilloskop und Demoszene wurden etwas schneller
(21,3 → 23,5 und 41,6 → 42,9), vermutlich durch das gepackte Mischen der Farben; beim
Oszilloskop sind das vor allem die Leuchtlinien (im Modell 2 ms weniger pro Bild, gemessen 4 ms).
Der Gesamtwert stieg von 7,69 auf 8,89. Seit dem Start ist die DOS-Edition damit gut doppelt so
schnell.

Die neue Zeile in `BENCH.TXT` teilt die 183 ms des Würfel-Renderers auf:

```
CUBE DRAW: FACES  48.1  MANDELBROT 113.7  FILL  16.1
```

Das Füllen der Seiten, um das es anfangs ging, kostet nur noch 16 ms. Fast zwei Drittel gehen an
die Mandelbrot-Seite. Überschlagen aus der Mandelbrot-Szene (3,5 Millionen Iterationen und ein
Bild mit 64.000 Pixeln in gut einer Sekunde) sind davon rund 75 ms das gewollte Rechnen und rund
40 ms das Kopieren, mehr als das Modell meint: Die Palette allein füllt mit 8 KB den ganzen
Daten-Cache.

Das Modell lag diesmal so:

| Ansicht | Modell vorher | Modell nachher | Pentium vorher | Pentium nachher |
|---|---|---|---|---|
| Würfel | 336 ms | 161 ms | 374 ms | 203 ms |
| Spektrum 3D | 87 ms | 49 ms | 62 ms | 41 ms |
| Mandelbrot | 885 ms | 699 ms | 1157 ms | 1065 ms |

Beim Würfel hat es die Ersparnis gut getroffen (175 gegen 171 ms). Beim 3D-Spektrum schätzte es
sie fast doppelt so hoch (38 gegen 21 ms), beim Mandelbrot doppelt so hoch (186 gegen 92 ms).
Die Mandelbrot-Szene lässt sich allerdings schlecht vergleichen: Wo der Zoom gerade steht, ist
bei jedem Lauf anders (siehe die Spalten 1ST und PIC/S).

Eine scheinbare Verschlechterung beim Voxel (4,30 → 3,86) ist keine: Messung 4 war dort ein
Ausreißer. Ihr erstes Bild brauchte 117 ms statt wie in allen anderen Läufen rund 330 ms, und
die Messungen 3, 5 und 6 lagen bei 3,68, 3,80 und 3,74.

**Erkenntnis.** Auch der zweite berühmte Trick hätte allein wenig gebracht. Die Zeit steckte zu
großen Teilen an einer unscheinbaren Stelle, dem Kopieren eines kleinen Bildes, und zwar wegen
eines Befehls, den man auf heutigen Rechnern für billig hält: der Multiplikation ganzer Zahlen.
Und die Annahme aus Abschnitt 6, die langsamen Ansichten seien durch ihre eigentliche Rechnung
begrenzt, stimmte für den Würfel nicht: Gerechnet hat er nur ein Sechstel der Zeit.

---

## 4. Was wir über den Pentium gelernt haben

- **Der Übergang von Gleitkomma zu ganzen Zahlen ist teuer,** nicht das Gleitkomma selbst. Rusts
  `as` braucht auf der x87-FPU zwei Umschaltungen des Rundungsmodus mit dem langsamen `FLDCW`. Festkomma in den inneren Schleifen hat immer wieder geholfen: bei den Linien, beim
  3D-Spektrum, beim Mischer und in Runde 6 beim Würfel und beim Mandelbrot-Bild. Wo eine
  Umwandlung bleiben muss, rundet `round_i32` ohne Umschalten.
- **Ganze Zahlen zu multiplizieren kostet 9 Takte,** eine Division 46, und keine von beiden lässt
  sich paaren. Gleitkomma-Multiplikationen sind auf dem Pentium schneller. Tabellen und gepackte
  Rechnungen (zwei Farbkanäle in einer Multiplikation) haben in Runde 6 viel gebracht.
- **Die FPU rechnet nebenher.** Eine `FDIV` dauert 39 Takte, aber die Ganzzahl-Einheiten
  arbeiten währenddessen weiter. Quake 1 hat das ausgenutzt, der Würfel tut es jetzt auch.
- **Der Daten-Cache lädt beim Schreiben nicht.** Verstreute Schreibzugriffe sind deutlich
  teurer als fortlaufende. Verstreut lesen ist dagegen in Ordnung.
- **8 KB Daten-Cache sind wenig.** Ein Bild in RGBA hat 256 KB, die FFT über 4096 Werte arbeitet
  auf 32 KB. Alles, was die Datenmenge pro Bild verkleinert, hilft doppelt.
- **Die Grafikkarte war nie das Problem.** Die Hercules Dynamite 128 nahm das ganze Bild
  (64 000 Bytes) in rund 1,4 ms an. Mit einer ISA-Karte, die oft nur wenige MB/s schafft, wäre
  das ganz anders gewesen; dort hätte sich das Kopieren nur der geänderten Bereiche viel mehr
  gelohnt, und der Mode X vermutlich auch nicht. Die „128 Bit“ im Namen beschreiben übrigens den
  internen Datenweg des Grafikbeschleunigers; der Weg vom Prozessor zur Karte ist der PCI-Bus mit
  32 Bit.
- **Der Interrupt bremst alles.** Was im Interrupt läuft, fehlt jeder anderen Stufe. Darum
  brachten die Änderungen am Ton jedes Mal mehr als geschätzt, auch bei den langsamen Ansichten.

## 5. Was wir über das Optimieren gelernt haben

- **Messen statt schätzen.** Meine Schätzung für den Ton lag um den Faktor zehn daneben. Erst
  die Messung auf dem echten Rechner hat die Reihenfolge der Arbeit bestimmt.
- **Auf dem Zielrechner messen.** DOSBox und callgrind sind unverzichtbar zum Entwickeln und
  für die CI, aber ihre Zahlen sind nicht die des Pentium. Der Testrahmen sagt, was sich
  ändert; wie teuer es ist, sagt nur der Pentium.
- **Aufschlüsseln, nicht nur zählen.** Die Bildrate allein hätte beim ersten Mode X nur
  „langsamer“ gesagt. Die Aufteilung nach Stufen zeigte sofort die Umrechnung als Ursache.
- **Ein Maß, das alle Ansichten fair gewichtet.** Das geometrische Mittel verhindert, dass die
  schnellste Ansicht das Ergebnis bestimmt.
- **Prüfungen machen Mut.** Bitgenaue Referenzbilder, der Vergleich mit und ohne Zwischenspeicher,
  die Prüfung der teilweisen Umrechnung und der Klangvergleich der Mischer haben jede Änderung
  abgesichert. Ohne sie hätte jede Runde mit der Frage geendet, ob jetzt irgendwo etwas kaputt
  ist.
- **Bewusst abwägen.** 22 kHz statt 44,1 kHz ist ein Tausch von Klangreserve gegen Tempo, der
  bei MOD-Dateien kaum etwas kostet. Er ist als Option umkehrbar und dokumentiert.
- **Die Messfehler kennen.** Jede Runde war ein einzelner Lauf mit 15 Sekunden pro Szene. Der
  Würfel schwankte zwischen zwei Läufen ohne passende Änderung um 4 %. Unterschiede in dieser
  Größe sind kein Ergebnis.

---

## 6. Was noch ginge

Die folgenden Ideen sind geschätzt, nicht gemessen:

- **Palettenumrechnung:** Bei der Demoszene ist sie mit knapp 8 von 24 ms ein Drittel des
  Bildes, weil im Plasma fast jedes Pixel eine andere Farbe hat. Eine engere Schleife ohne
  Bereichsprüfungen könnte etwa 10 % bringen.
- **Der restliche Ton (12 %):** Er kommt vor allem von den Kanalsignalen für die Anzeige, die
  noch als Gleitkomma geschrieben werden, und von den Kopien für den Renderer. Als 16-Bit-Werte
  oder nur jedes zweite Sample wären sie billiger.
- **Mode X mit weniger Kopierarbeit:** Jede Seite bräuchte nur die Bereiche, die sich seit ihrem
  letzten Einsatz vor drei Bildern geändert haben. Dann könnte der Mode X den Modus 13h
  schlagen.
- **Das Oszilloskop selbst:** Es zeichnet viele Linien mit Leuchteffekt. Weniger Punkte in der
  XY-Figur oder dünnere Linien unter DOS würden helfen.
- **Die langsamen Ansichten** (Mandelbrot, Voxel, See): Beim Würfel stimmte die Annahme nicht,
  sie seien durch ihre eigentliche Rechnung begrenzt (siehe Runde 6). Voxel und See wären mit
  dem Kostenmodell als Nächstes zu untersuchen.
- **Auf heutigen PCs: der Grafikspeicher.** Dort ist das Kopieren in den VGA-Speicher der
  größte Posten (siehe Abschnitt 7). Eine Idee, ungetestet: Das Programm läuft im Ring 0 und
  dürfte die Speicherart für A0000h–BFFFFh über die festen MTRRs auf „Write-Combining“ stellen,
  sodass die CPU die Schreibzugriffe zu großen Paketen bündelt.
- **Der Würfel:** Die Mandelbrot-Seite kostet 114 von 183 ms, vor allem durch den festen
  Rechenanteil von 300.000 Iterationen pro Bild. Inzwischen wird die Seite 3,5-mal pro Sekunde
  neu fertig. Ein fester Anteil pro *Sekunde* statt pro Bild, etwa für ein bis zwei neue Bilder
  pro Sekunde, würde den Würfel auf geschätzt gut 6 Bilder pro Sekunde bringen.

---

## 7. Zum Vergleich: ein Haswell von 2013

Seit es den Betrieb ohne Sound Blaster gibt ([DOS.md](DOS.md#ohne-sound-blaster)), läuft die
DOS-Edition auch auf heutigen PCs, mit Ton über Intel HD Audio. Gemessen haben wir auf einem
**Intel Core i7-4770** (Haswell, 2013): vier Kerne mit acht Threads, 3,4 GHz (mit Turbo bis
3,9 GHz), 8 MB L3-Cache, unter FreeDOS mit HIMEMX und ohne Speichermanager, der Ton über den
Realtek ALC898 des Boards mit 44,1 kHz. Das Programm nutzt einen der acht Threads und nur
Befehle, die schon der Pentium kannte: x87 für Gleitkomma, nichts von MMX, SSE oder AVX2, die
der Prozessor alle hätte.

| Ansicht | Pentium 133 | Core i7-4770 | |
|---|---|---|---|
| Oszilloskop | 23,5 | 459,5 | ×20 |
| Spektrum 2D | 26,6 | 485,4 | ×18 |
| Spektrum 3D | 24,7 | 391,6 | ×16 |
| Mandelbrot | 0,94 | 61,7 | ×66 |
| Würfel | 4,92 | 227,1 | ×46 |
| Voxel | 3,86 | 198,7 | ×51 |
| See | 3,30 | 233,9 | ×71 |
| Demoszene | 42,9 | 503,2 | ×12 |
| **Gesamtwert** | 8,89 | 270,4 | ×30 |

Der Gesamtwert steigt etwas stärker als die Taktfrequenz (×25). Die einzelnen Ansichten
verhalten sich aber ganz verschieden:

- **Die schnellen Ansichten hängen am Grafikspeicher.** Beim Oszilloskop, den Spektren und der
  Demoszene braucht der Renderer 0,1 bis 0,6 ms pro Bild, das Kopieren in den VGA-Speicher aber
  1,8 ms, also den größten Teil der Zeit. Auf dem Pentium 133 mit der Tseng ET6000 dauerte
  dieselbe Kopie nur 0,9 bis 1,2 ms. Die ET6000 war für genau diesen Weg gebaut; bei einem
  heutigen PC ist der alte VGA-Speicher bei A0000h nur noch ein Weg der Kompatibilität, auf den
  niemand mehr achtet.
- **Pro Takt rechnet der Haswell 3- bis 5-mal so viel.** Rechnet man die Zeiten des Renderers
  auf gleiche Taktfrequenz um, schafft er bei Mandelbrot, Würfel und Voxel etwa das Dreifache
  des Pentiums, beim See das Fünffache: mehrere Befehle pro Takt, Ausführung außerhalb der
  Reihenfolge, gute Sprungvorhersage, eine Ganzzahl-Multiplikation in 3 statt 9 Takten.

  | Renderer (ms pro Bild) | Pentium 133 | Core i7-4770 | | pro Takt |
  |---|---|---|---|---|
  | Mandelbrot | 1034,2 | 13,9 | ×74 | ×2,9 |
  | Würfel | 182,5 | 2,4 | ×76 | ×3,0 |
  | Voxel | 247,6 | 3,0 | ×83 | ×3,3 |
  | See | 282,1 | 2,2 | ×128 | ×5,1 |

- **Der Ton kostet fast nichts mehr:** 0,2 % der Zeit im Interrupt statt 12 %, obwohl der
  Haswell mit 44,1 statt 22 kHz mischt (HD-Audio-Codecs beginnen bei 44,1 kHz).
- **Beim normalen Abspielen** (Spalte 70HZ) läuft jede Ansicht mit den vollen 70 Bildern pro
  Sekunde, außer dem Mandelbrot-Zoom mit knapp 40. Mit seinem festen Rechenanteil kostet ein
  Bild dort gut 16 ms, mehr als die 14,3 ms von einem Strahlrücklauf zum nächsten; meist wartet
  es deshalb auf den übernächsten.

Ein Irrtum gehört auch hierher. Der erste Lauf auf dem Haswell, noch ohne Ton, zeigte Voxel und
See nur bei gut 110 Bildern pro Sekunde, pro Takt kaum schneller als der Pentium. Daraus hatte
ich auf die Speicherzugriffe als Bremse geschlossen. Die bessere Erklärung: Beide liefen in
diesem Lauf vermutlich im feinen Modus (Taste R), der zwei- bis dreimal so viel kostet; die
übrigen Ansichten waren in beiden Läufen gleich schnell. Seitdem misst der Benchmark unter DOS
die Voxel immer im groben Modus, wie beim Start.

Eine Kleinigkeit zur Taktfrequenz: Die Zeile `CPU 3392 MHZ` misst, wie schnell der
Zeitstempelzähler läuft. Beim Haswell zählt er immer mit der Nennfrequenz (in `/proc/cpuinfo`
unter Linux an den Merkmalen `constant_tsc` und `nonstop_tsc` zu erkennen), auch wenn der Kern
im Turbo schneller läuft. Die Millisekunden stimmen trotzdem, denn sie kommen aus demselben
Zähler, umgerechnet mit der Abspielposition.

### Derselbe Haswell unter UEFI

Auf demselben PC läuft auch die [UEFI-Edition](UEFI.md), direkt von der Firmware gestartet,
mit Ton über denselben Codec. Gemessen haben wir ihre erste Fassung, die noch genau wie DOS in
320 × 200 rechnete (die heutige zeichnet in Full HD). Renderer, Festkomma-Mischer und Benchmark
waren dieselben wie unter DOS; anders sind der Befehlssatz (x86-64 mit SSE2 statt 32 Bit mit x87) und der Weg des Bildes
(Framebuffer der Firmware mit 640 × 480, das Bild zweifach vergrößert, nur geänderte Pixel,
statt VGA-Speicher bei A0000h).

| Ansicht | DOS | UEFI | |
|---|---|---|---|
| Oszilloskop | 459,5 | 4404 | ×9,6 |
| Spektrum 2D | 485,4 | 5219 | ×10,8 |
| Spektrum 3D | 391,6 | 483,2 | ×1,2 |
| Mandelbrot | 61,7 | 53,7 | ×0,87 |
| Würfel | 227,1 | 230,7 | ×1,0 |
| Voxel | 198,7 | 214,6 | ×1,1 |
| See | 233,9 | 135,0 | ×0,58 |
| Demoszene | 503,2 | 5529 | ×11 |
| **Gesamtwert** | 270,4 | 620,7 | ×2,3 |

Zwei Dinge ziehen in entgegengesetzte Richtungen:

- **Der Renderer rechnet unter UEFI 1,3- bis 2-mal so schnell:** Mandelbrot 10,4 statt 13,9 ms,
  Würfel 1,6 statt 2,4, Voxel 1,8 statt 3,0, See 1,1 statt 2,2. Derselbe Rust-Code, aber für
  x86-64 übersetzt: Gleitkomma in SSE-Registern statt auf dem x87-Stapel, billige Umwandlungen
  in ganze Zahlen, doppelt so viele Register. Ein Rest Unsicherheit bleibt, denn ob die Firmware
  den Kern mit demselben Takt laufen lässt wie unter DOS, verrät der Zeitstempelzähler nicht.
- **Das Kopieren hängt davon ab, wie viel sich ändert.** Unter DOS kostete es immer 1,8 ms,
  unter UEFI zwischen nichts und 8,2 ms. Oszilloskop, Spektrum 2D und Demoszene ändern pro Bild
  nur wenige Pixel; die Kopie fällt praktisch weg, und diese Ansichten laufen zehnmal so schnell.
  Beim Mandelbrot-Zoom und beim See ändert sich fast jedes Pixel, und dann schreibt das Programm
  vierfach vergrößert 1 MB statt 64 KB. Die Firmware lässt den Framebuffer ungepuffert (ohne
  Write-Combining): 8,2 ms für 1 MB sind rund 125 MB/s. Pro Byte ist das zwar dreieinhalbmal so
  schnell wie der alte VGA-Speicher (64 KB in 1,8 ms), aber es sind 16-mal so viele Bytes.
  Deshalb ist der See unter UEFI langsamer als unter DOS.

Beim normalen Abspielen schaffen alle Ansichten außer dem Mandelbrot-Zoom die vollen 70 Bilder
pro Sekunde. Die Spalte 70HZ rechnete in dieser Fassung noch wie unter DOS mit ganzen
Bildwechseln; ohne Strahlrücklauf, auf den die UEFI-Fassung warten könnte, kam der
Mandelbrot-Zoom mit knapp 19 ms pro Bild eher auf gut 50 als auf 38 Bilder pro Sekunde. Die
heutige Fassung rechnet die Spalte so. Der ungepufferte Framebuffer hat außerdem zum
Write-Combining der heutigen Fassung geführt, ohne das Full HD nicht flüssig liefe.

### Full HD, und noch einmal DOS

Die heutige UEFI-Fassung zeichnet in 1920 × 1080 mit den Einstellungen des Browsers. Ihr erster
Lauf auf dem Haswell kam auf einen Gesamtwert von 37,8. Gebremst hat fast nur das Kopieren in
den Framebuffer, der noch ungepuffert war: bis zu 46 ms pro Bild, beim See 39 von 49 ms
(Einzelheiten in [UEFI.md](UEFI.md#auf-dem-haswell)). Das Zeichnen selbst kostete bei Würfel,
Voxel und See nur das 6- bis 8-fache von 320 × 200, obwohl es 32-mal so viele Pixel sind. Mit
Write-Combining über die Seitenattribute kopiert der Haswell ein volles Bild in 4,9 statt
45,8 ms, und der Gesamtwert steigt auf 109,5; die meisten Ansichten laufen dann beim normalen
Abspielen mit den vollen 70 Bildern pro Sekunde.

Am selben Abend lief auch die DOS-Edition noch einmal, nachdem ihr gemeinsamer Teil mit der
UEFI-Edition nach `dos/play.rs` umgezogen war: auf dem Haswell Gesamtwert 270,5 statt 270,4,
jede Ansicht auf weniger als ein Prozent gleich, auf dem Pentium 133 8,91 statt 8,89. Dort
weicht nur der Mandelbrot-Zoom ab (0,86 statt 0,94 Bilder pro Sekunde). Bei unter einem Bild
pro Sekunde sind 15 Sekunden nur gut ein Dutzend Bilder, und die Palette brauchte diesmal
38 statt 26 ms pro Bild; das Bild war also ein anderes, vermutlich eine andere Stelle der Fahrt.
Die Demoszene war dafür 5 % schneller. Die Aufteilung hat nichts gekostet.

### Ein Laptop von 2025

Der dritte Rechner ist ein MSI Vector 17 HX AI A2XW mit **Intel Core Ultra 9 275HX** (Arrow
Lake, 2025): 8 Performance- und 16 Effizienzkerne, bis 5,4 GHz, 36 MB L3-Cache. Gemessen hat ihn
bisher nur die UEFI-Edition in Full HD; Ton gab es erst ab dem dritten Lauf (warum, steht in
[UEFI.md](UEFI.md#auf-dem-msi-laptop)). Die drei Läufe kamen auf 247,1, 252,4 und 248,9, jede
Ansicht auf höchstens 5 % gleich; die Tabellen zeigen den ersten. Alle Gesamtwerte bisher:

| Rechner | Edition | Bild | Gesamtwert |
|---|---|---|---|
| Pentium 133 | DOS | 320 × 200 | 8,91 |
| Core i7-4770 (2013) | DOS | 320 × 200 | 270,5 |
| Core i7-4770 | UEFI, erste Fassung | 320 × 200, zweifach vergrößert | 620,7 |
| Core i7-4770 | UEFI | 1920 × 1080 | 109,5 |
| Core Ultra 9 275HX (2025) | UEFI | 1920 × 1080 | 247,1 |
| Core i5-3210M (2012), HP-Laptop | DOS | 320 × 200 | 247,0 |
| Core i5-3210M (2012), HP-Laptop | UEFI | 1024 × 768 | 130,3 (zweiter Lauf 131,1) |

Vergleichen lassen sich nur Zeilen mit derselben Bildgröße. Die Firmware des HP-Laptops bietet
nur 1024 × 768 an. Ungefähr vergleichbar wären alle drei UEFI-Rechner mit `/L`: Dann rechnet der
Renderer überall in 320 × 200, nur das Vergrößern und Kopieren hängt noch vom Bildschirm ab. In Full HD ist der Laptop gut
doppelt so schnell wie der Haswell, in jeder Ansicht zwischen dem 2,0- und dem 2,6-fachen:

| Ansicht | Core i7-4770 | Core Ultra 9 275HX | |
|---|---|---|---|
| Oszilloskop | 260,9 | 609,9 | ×2,3 |
| Spektrum 2D | 168,1 | 439,3 | ×2,6 |
| Spektrum 3D | 178,0 | 418,7 | ×2,4 |
| Mandelbrot | 34,3 | 72,0 | ×2,1 |
| Würfel | 64,7 | 141,1 | ×2,2 |
| Voxel | 61,1 | 124,4 | ×2,0 |
| See | 81,0 | 172,3 | ×2,1 |
| Demoszene | 242,2 | 569,9 | ×2,4 |
| **Gesamtwert** | 109,5 | 247,1 | ×2,3 |

- **Der Renderer rechnet etwa doppelt so schnell.** Mandelbrot 11,5 statt 22,7 ms, Würfel 5,4 statt
  10,8, Voxel 6,2 statt 12,0, See 3,9 statt 7,6. Das ist derselbe Code auf einem Kern, ohne
  AVX oder mehrere Threads. Zwölf Jahre haben also auf einem einzelnen Kern etwa das Doppelte
  gebracht; vom Pentium 133 zum Haswell war es beim Renderer das 74- bis 128-fache.
  Pro Takt lässt sich der Laptop nicht sauber vergleichen: Sein Zeitstempelzähler läuft mit
  3072 MHz, wie schnell der Kern unter der Firmware wirklich lief, verrät er nicht. Im vollen
  Turbo beider (5,4 statt 3,9 GHz) bliebe pro Takt etwa das 1,4-fache.
- **Der Framebuffer ist fast dreimal so schnell.** Ein vollständig geändertes Full-HD-Bild
  (8 MB) kostet 1,8 statt 4,9 ms, rund 4,6 statt 1,7 GB/s, beide Male mit Write-Combining. Der
  alte VGA-Speicher bei A0000h kam beim Haswell unter DOS auf rund 36 MB/s (64 KB in 1,8 ms).
- **Beim normalen Abspielen** schafft der Laptop in jeder Ansicht die vollen 70 Bilder pro
  Sekunde, außer dem Mandelbrot-Zoom mit 66; der Haswell schafft beim Würfel und den Voxeln gut
  60 und beim Mandelbrot-Zoom 34.

### Ein HP-Laptop von 2012 unter DOS

Der vierte Rechner, ein HP-Laptop mit **Core i5-3210M** (Ivy Bridge, 2012: zwei Kerne mit je
zwei Threads, 2,5 GHz, im Turbo 3,1 GHz, 3 MB L3-Cache), lief auch unter DOS. Damit lässt er sich
direkt mit dem nur ein Jahr jüngeren Haswell vergleichen, einem Desktop-Prozessor (3,4 GHz, im
Turbo 3,9 GHz):

| Ansicht | Core i7-4770 | Core i5-3210M | |
|---|---|---|---|
| Oszilloskop | 460,9 | 485,9 | ×1,05 |
| Spektrum 2D | 486,6 | 527,6 | ×1,08 |
| Spektrum 3D | 392,3 | 380,5 | ×0,97 |
| Mandelbrot | 61,5 | 46,6 | ×0,76 |
| Würfel | 227,3 | 185,6 | ×0,82 |
| Voxel | 198,1 | 157,4 | ×0,79 |
| See | 233,3 | 188,3 | ×0,81 |
| Demoszene | 504,2 | 554,3 | ×1,10 |
| **Gesamtwert** | 270,5 | 247,0 | ×0,91 |

- **Wo der Renderer zählt, liegt der Haswell vorn.** Mandelbrot 14,0 statt 19,3 ms, Würfel 2,4
  statt 3,6, Voxel 3,0 statt 4,5, See 2,2 statt 3,5: das 1,4- bis 1,6-fache. Die
  Zeitstempelzähler laufen mit 3392 und 2494 MHz, im Verhältnis 1,36; pro Takt bleibt dem
  Haswell also nur ein kleiner Vorsprung.
- **Wo das Kopieren zählt, liegt der HP vorn.** Oszilloskop, 2D-Spektrum und Demoszene zeichnen
  kaum etwas und schreiben vor allem die 64 KB in den VGA-Speicher. Das dauert auf dem HP 1,5 bis
  1,6 ms (rund 42 MB/s), auf dem Haswell 1,8 bis 1,9 ms. Der alte VGA-Speicher ist auf beiden
  langsam, beim Laptop nur etwas weniger.
- **Vom Pentium 133 zum HP** ist der Gesamtwert auf das 28-fache gestiegen (8,91 zu 247,0).

---

## Anhang: die Messungen

Messung 1 bis 7 auf demselben Pentium 133 mit Sound Blaster 16, `RTRACK /B`, 15 Sekunden pro Szene.
Ab Messung 7 steht unter den Details die Zeile `CUBE DRAW`.
Bis Runde 3 enthielt die letzte Zeile der Erklärung „as in normal play“, ab Runde 5 den Hinweis
auf den Mode X; die Zahlen sind gleich gemeint.

### Messung 1: Ausgangsstand (44,1 kHz, Gleitkomma-Mischer, FFT über 4096 Werte)

```
RUSTRACKER BENCHMARK  15 S PER SCENE  320 X 200
SCENE          FPS   MIN      MS    1ST  PIC/S
OSCILLOSCOPE  12.5  11.7    80.3     69      -
SPECTRUM 2D   11.0  10.8    90.5     68      -
SPECTRUM 3D   10.1  9.68    98.7     75      -
MANDELBROT    0.59  0.44  1689.2    954   0.33
CUBE          1.65  1.42   604.2    493   1.02
VOXEL         2.97  1.95   337.0    192   0.53
LAKE          1.96  1.94   510.2    532      -
DEMO SCENE    17.2  16.0    58.3     46      -
SCORE (GEOMETRIC MEAN OF FPS) 4.38

DOS DETAILS  CPU 134 MHZ  MS PER FRAME
SCENE           IN  DRAW   PAL   VGA  SND%  70HZ
OSCILLOSCOPE   5.7  57.2  15.0   2.4  42.1  11.2
SPECTRUM 2D   31.2  41.0  15.8   2.4  43.6  10.1
SPECTRUM 3D   29.7  52.6  13.4   2.6  41.7   9.4
MANDELBROT     4.51663.3  17.7   2.6  41.4   0.6
CUBE          31.5 552.0  17.4   2.9  42.4   1.6
VOXEL          5.3 314.6  14.6   2.4  41.7   2.9
LAKE          29.9 458.8  18.1   3.4  42.6   1.9
DEMO SCENE     6.0  32.9  16.8   2.6  42.3  15.3
```

### Messung 2: 22 kHz, FFT über 2048 Werte

```
RUSTRACKER BENCHMARK  15 S PER SCENE  320 X 200
SCENE          FPS   MIN      MS    1ST  PIC/S
OSCILLOSCOPE  16.7  15.8    60.0     51      -
SPECTRUM 2D   19.1  18.7    52.2     47      -
SPECTRUM 3D   14.2  12.7    70.7     77      -
MANDELBROT    0.69  0.60  1443.4    722   0.25
CUBE          2.43  2.00   411.7    339   1.12
VOXEL         3.53  2.67   283.2    163   0.60
LAKE          2.82  2.74   354.4    343      -
DEMO SCENE    27.0  23.5    37.1     25      -
SCORE (GEOMETRIC MEAN OF FPS) 6.15

DOS DETAILS  CPU 134 MHZ  MS PER FRAME
SCENE           IN  DRAW   PAL   VGA  SND%  70HZ
OSCILLOSCOPE   4.2  44.1  10.3   1.3  20.8  15.1
SPECTRUM 2D   10.6  29.9  10.0   1.6  21.2  17.0
SPECTRUM 3D   11.3  48.5   9.4   1.4  20.2  12.9
MANDELBROT     5.11407.8  29.2   1.3  20.0   0.7
CUBE          11.2 386.3  12.2   2.3  20.3   2.4
VOXEL          4.6 267.0   9.9   1.9  20.2   3.5
LAKE          10.8 328.4  13.3   1.4  20.5   2.8
DEMO SCENE     2.7  21.7  11.0   1.6  21.4  23.4
```

### Messung 3: Knopfleiste und Seitenleiste nur bei Änderungen

```
RUSTRACKER BENCHMARK  15 S PER SCENE  320 X 200
SCENE          FPS   MIN      MS    1ST  PIC/S
OSCILLOSCOPE  19.2  17.8    52.2     52      -
SPECTRUM 2D   23.1  22.7    43.2     38      -
SPECTRUM 3D   15.2  13.1    65.8     85      -
MANDELBROT    0.72  0.59  1386.2    641   0.33
CUBE          2.33  2.06   429.1    353   1.33
VOXEL         3.68  2.71   271.6    385   0.53
LAKE          2.90  2.85   345.4    333      -
DEMO SCENE    36.7  29.7    27.3     30      -
SCORE (GEOMETRIC MEAN OF FPS) 6.77

DOS DETAILS  CPU 134 MHZ  MS PER FRAME
SCENE           IN  DRAW   PAL   VGA  SND%  70HZ
OSCILLOSCOPE   3.8  38.1   9.0   1.3  20.6  16.6
SPECTRUM 2D    8.6  24.9   8.6   1.1  21.1  19.8
SPECTRUM 3D   10.5  46.3   7.9   1.1  20.0  13.8
MANDELBROT     5.11334.9  45.0   1.2  20.0   0.7
CUBE          11.6 406.2  10.2   1.7  20.3   2.3
VOXEL          4.5 257.9   8.2   1.2  20.2   3.6
LAKE          10.6 321.8  11.4   1.5  20.4   2.8
DEMO SCENE     2.0  15.6   8.6   1.0  21.1  28.6
```

### Messung 4: Festkomma-Mischer (Modus 13h)

```
RUSTRACKER BENCHMARK  15 S PER SCENE  320 X 200
SCENE          FPS   MIN      MS    1ST  PIC/S
OSCILLOSCOPE  21.3  20.3    46.9     46      -
SPECTRUM 2D   26.7  26.2    37.5     52      -
SPECTRUM 3D   16.2  14.4    61.6     77      -
MANDELBROT    0.86  0.66  1157.1    572   0.37
CUBE          2.67  2.27   374.0    315   1.24
VOXEL         4.30  3.03   232.4    117   0.66
LAKE          3.20  3.17   312.3    306      -
DEMO SCENE    41.6  33.6    24.0     16      -
SCORE (GEOMETRIC MEAN OF FPS) 7.69

DOS DETAILS  CPU 134 MHZ  MS PER FRAME
SCENE           IN  DRAW   PAL   VGA  SND%  70HZ
OSCILLOSCOPE   3.3  34.7   7.9   1.0  12.0  18.2
SPECTRUM 2D    7.1  21.3   7.9   1.2  12.4  21.6
SPECTRUM 3D    9.7  44.0   7.0   0.9  11.6  14.9
MANDELBROT     4.41133.0  18.3   1.4  11.3   0.9
CUBE          10.1 354.1   8.8   1.1  11.6   2.6
VOXEL          3.3 220.1   7.8   1.1  11.5   4.2
LAKE           9.7 291.2   9.8   1.4  11.6   3.1
DEMO SCENE     1.7  13.7   7.7   0.9  12.2  32.8
```

### Messung 5: Mode X, erster Versuch (nach Ebenen sortierte Umrechnung)

```
RUSTRACKER BENCHMARK  15 S PER SCENE  320 X 200
SCENE          FPS   MIN      MS    1ST  PIC/S
OSCILLOSCOPE  17.2  16.1    58.3     64      -
SPECTRUM 2D   20.1  19.5    49.8     45      -
SPECTRUM 3D   14.6  13.1    68.5     84      -
MANDELBROT    0.78  0.60  1285.1    548   0.45
CUBE          2.46  2.20   406.5    304   1.49
VOXEL         3.80  2.96   263.3    341   0.60
LAKE          3.10  3.05   322.5    315      -
DEMO SCENE    27.8  22.7    35.9     35      -
SCORE (GEOMETRIC MEAN OF FPS) 6.49

DOS DETAILS  CPU 134 MHZ  MS PER FRAME
SCENE           IN  DRAW   PAL   VGA  SND%  70HZ
OSCILLOSCOPE   3.5  34.8  16.9   3.0  12.0  15.4
SPECTRUM 2D    9.1  21.2  16.7   2.7  12.3  17.9
SPECTRUM 3D    9.7  40.3  15.7   2.9  11.6  13.3
MANDELBROT     3.21236.7  43.2   1.9  11.3   0.8
CUBE          10.2 376.9  16.7   2.6  11.6   2.4
VOXEL          3.5 240.5  16.8   2.4  11.5   3.7
LAKE          10.1 289.2  20.4   2.6  11.6   3.0
DEMO SCENE     2.4  13.5  16.7   3.2  12.1  23.8
```

### Messung 6: Mode X, zweiter Versuch (heute Option `/X`)

```
RUSTRACKER BENCHMARK  15 S PER SCENE  320 X 200
SCENE          FPS   MIN      MS    1ST  PIC/S
OSCILLOSCOPE  19.0  17.6    52.7     52      -
SPECTRUM 2D   22.7  21.9    44.0     25      -
SPECTRUM 3D   15.4  13.9    64.8     82      -
MANDELBROT    0.80  0.59  1256.9    559   0.40
CUBE          2.57  2.28   389.6    318   1.32
VOXEL         3.74  3.04   267.7    323   0.66
LAKE          3.14  3.10   318.0    309      -
DEMO SCENE    33.8  27.5    29.6     21      -
SCORE (GEOMETRIC MEAN OF FPS) 6.94

DOS DETAILS  CPU 134 MHZ  MS PER FRAME
SCENE           IN  DRAW   PAL   VGA  SND%  70HZ
OSCILLOSCOPE   3.5  35.1   8.1   5.9  12.0  16.5
SPECTRUM 2D    8.3  21.5   8.6   5.5  12.4  19.4
SPECTRUM 3D    9.7  42.0   7.5   5.6  11.5  14.1
MANDELBROT     3.71236.6  11.6   4.9  11.3   0.8
CUBE           9.6 365.2   9.6   5.5  11.6   2.5
VOXEL          3.7 251.2   7.2   5.4  11.5   3.6
LAKE           9.7 291.1  11.1   6.0  11.6   3.1
DEMO SCENE     2.1  13.5   8.5   5.5  12.2  26.6
```

In Messung 5 und 6 steht in der Spalte FPS die Bildrate im Mode X, der auch beim Abspielen nicht
wartet. Die Spalte 70HZ schätzt dort, was Modus 13h mit Warten schaffen würde.

### Messung 7: Würfel nach Art von Quake 1, Mandelbrot-Kopie und 3D-Spektrum in Festkomma (Modus 13h, heutiger Stand)

```
RUSTRACKER BENCHMARK  15 S PER SCENE  320 X 200
SCENE          FPS   MIN      MS    1ST  PIC/S
OSCILLOSCOPE  23.5  22.4    42.5     48      -
SPECTRUM 2D   26.6  26.3    37.5     27      -
SPECTRUM 3D   24.7  24.3    40.5     49      -
MANDELBROT    0.94  0.73  1064.9    304   0.31
CUBE          4.92  4.29   203.4    189   3.46
VOXEL         3.86  3.20   259.3    342   0.65
LAKE          3.30  3.26   302.9    310      -
DEMO SCENE    42.9  32.7    23.3     16      -
SCORE (GEOMETRIC MEAN OF FPS) 8.89

DOS DETAILS  CPU 134 MHZ  MS PER FRAME
SCENE           IN  DRAW   PAL   VGA  SND%  70HZ
OSCILLOSCOPE   3.0  30.5   8.0   1.0  12.0  20.2
SPECTRUM 2D    7.1  20.7   8.5   1.2  12.4  21.8
SPECTRUM 3D    7.5  24.3   7.6   1.1  11.8  19.9
MANDELBROT     3.61034.2  25.6   1.1  11.2   0.9
CUBE          10.0 182.5   9.6   1.2  11.7   4.7
VOXEL          3.7 247.6   6.9   1.1  11.4   3.7
LAKE           9.7 282.1   9.7   1.5  11.6   3.2
DEMO SCENE     1.6  12.8   7.9   0.9  12.3  33.0
CUBE DRAW: FACES  48.1  MANDELBROT 113.7  FILL  16.1
```

### Der Haswell unter UEFI in Full HD, mit Write-Combining über die Seitenattribute

```
RUSTRACKER BENCHMARK  15 S PER SCENE  1920 X 1080
SCENE          FPS   MIN      MS    1ST  PIC/S
OSCILLOSCOPE 260.9 232.9     3.8      6      -
SPECTRUM 2D  168.1 161.7     5.9      6      -
SPECTRUM 3D  178.0 172.4     5.6      6      -
MANDELBROT    34.3  29.9    29.2     31   7.66
CUBE          64.7  60.1    15.5     14   17.1
VOXEL         61.1  56.7    16.4     16   5.87
LAKE          81.0  78.0    12.3     10      -
DEMO SCENE   242.2 212.3     4.1      7      -
SCORE (GEOMETRIC MEAN OF FPS) 109.5

UEFI DETAILS  CPU 3392 MHZ  MS PER FRAME
SCENE           IN  DRAW   PAL   VGA  SND%  70HZ
OSCILLOSCOPE   0.0   1.4   2.0   0.4   0.2  70.1
SPECTRUM 2D    0.0   3.5   2.0   0.4   0.2  70.1
SPECTRUM 3D    0.0   2.2   1.8   1.6   0.2  70.1
MANDELBROT     0.0  22.7   1.6   4.9   0.2  34.3
CUBE           0.0  10.8   1.7   2.8   0.2  63.5
VOXEL          0.0  12.0   1.7   2.6   0.2  60.8
LAKE           0.0   7.6   1.6   3.1   0.2  70.1
DEMO SCENE     0.0   1.1   1.8   1.2   0.2  70.1
CUBE DRAW: FACES   1.5  MANDELBROT   6.4  FILL   2.5
```

### Der MSI-Laptop unter UEFI in Full HD (Core Ultra 9 275HX), noch ohne Ton

```
RUSTRACKER BENCHMARK  15 S PER SCENE  1920 X 1080
SCENE          FPS   MIN      MS    1ST  PIC/S
OSCILLOSCOPE 609.9 567.4     1.6      3      -
SPECTRUM 2D  439.3 431.0     2.3      2      -
SPECTRUM 3D  418.7 405.0     2.4      2      -
MANDELBROT    72.0  61.4    13.9     14   15.5
CUBE         141.1 135.6     7.1      7   36.0
VOXEL        124.4 116.7     8.0      4   10.3
LAKE         172.3 165.7     5.8      4      -
DEMO SCENE   569.9 537.4     1.8      2      -
SCORE (GEOMETRIC MEAN OF FPS) 247.1

UEFI DETAILS  CPU 3072 MHZ  MS PER FRAME
SCENE           IN  DRAW   PAL   VGA  SND%  70HZ
OSCILLOSCOPE   0.0   0.6   0.9   0.1   0.1  70.1
SPECTRUM 2D    0.0   1.3   0.9   0.1   0.1  70.1
SPECTRUM 3D    0.0   1.0   0.7   0.6   0.1  70.1
MANDELBROT     0.0  11.5   0.5   1.8   0.1  66.1
CUBE           0.0   5.4   0.6   1.1   0.1  70.1
VOXEL          0.0   6.2   0.7   1.1   0.1  70.1
LAKE           0.0   3.9   0.7   1.2   0.1  70.1
DEMO SCENE     0.0   0.5   0.8   0.4   0.1  70.1
CUBE DRAW: FACES   0.8  MANDELBROT   3.2  FILL   1.3
```

### Der HP-Laptop unter UEFI in 1024 × 768 (Core i5-3210M)

```
RUSTRACKER BENCHMARK  15 S PER SCENE  1024 X 768
SCENE          FPS   MIN      MS    1ST  PIC/S
OSCILLOSCOPE 315.6 268.4     3.2      7      -
SPECTRUM 2D  248.5 242.0     4.0      4      -
SPECTRUM 3D  210.2 205.9     4.8      5      -
MANDELBROT    33.9  30.9    29.5     33   8.13
CUBE          56.4  51.7    17.7     15   14.9
VOXEL         58.6  53.6    17.1     26   5.80
LAKE         111.4 109.2     9.0      8      -
DEMO SCENE   402.8 367.7     2.5      3      -
SCORE (GEOMETRIC MEAN OF FPS) 130.3

UEFI DETAILS  CPU 2494 MHZ  MS PER FRAME
SCENE           IN  DRAW   PAL   VGA  SND%  70HZ
OSCILLOSCOPE   0.0   1.7   1.2   0.3   0.3  70.1
SPECTRUM 2D    0.0   2.6   1.2   0.2   0.3  70.1
SPECTRUM 3D    0.0   2.6   1.0   1.1   0.2  70.1
MANDELBROT     0.0  25.2   0.8   3.4   0.3  33.9
CUBE           0.1  14.6   1.0   2.1   0.3  55.8
VOXEL          0.0  14.1   1.0   1.9   0.3  58.3
LAKE           0.0   5.7   0.9   2.3   0.3  70.1
DEMO SCENE     0.0   0.6   1.1   0.7   0.3  70.1
CUBE DRAW: FACES   2.5  MANDELBROT   9.9  FILL   1.9
```

### Der HP-Laptop unter DOS (Core i5-3210M, Modus 13h)

```
RUSTRACKER BENCHMARK  15 S PER SCENE  320 X 200
SCENE          FPS   MIN      MS    1ST  PIC/S
OSCILLOSCOPE 485.9 477.4     2.1      3      -
SPECTRUM 2D  527.6 521.4     1.9      2      -
SPECTRUM 3D  380.5 378.0     2.6      3      -
MANDELBROT    46.6  37.5    21.5      7   17.2
CUBE         185.6 168.1     5.4      5   96.6
VOXEL        157.4 152.7     6.4      8   34.7
LAKE         188.3 187.0     5.3      6      -
DEMO SCENE   554.3 545.6     1.8      2      -
SCORE (GEOMETRIC MEAN OF FPS) 247.0

DOS DETAILS  CPU 2494 MHZ  MS PER FRAME
SCENE           IN  DRAW   PAL   VGA  SND%  70HZ
OSCILLOSCOPE   0.0   0.3   0.2   1.5   0.3  70.1
SPECTRUM 2D    0.0   0.2   0.2   1.5   0.3  70.1
SPECTRUM 3D    0.0   0.8   0.2   1.6   0.3  70.1
MANDELBROT     0.0  19.3   0.5   1.6   0.3  36.1
CUBE           0.0   3.6   0.2   1.6   0.3  70.1
VOXEL          0.0   4.5   0.2   1.6   0.3  70.1
LAKE           0.0   3.5   0.2   1.6   0.3  70.1
DEMO SCENE     0.0   0.1   0.1   1.5   0.3  70.1
CUBE DRAW: FACES   1.2  MANDELBROT   2.1  FILL   0.2
```

### Der Pentium 133 nach der Aufteilung in `dos/dos.rs` und `dos/play.rs` (Modus 13h)

```
RUSTRACKER BENCHMARK  15 S PER SCENE  320 X 200
SCENE          FPS   MIN      MS    1ST  PIC/S
OSCILLOSCOPE  23.8  22.7    42.1     61      -
SPECTRUM 2D   26.7  26.2    37.5     27      -
SPECTRUM 3D   24.8  24.4    40.3     49      -
MANDELBROT    0.86  0.78  1156.2    331   0.20
CUBE          4.91  4.20   203.7    206   3.12
VOXEL         3.99  3.22   250.7    349   0.66
LAKE          3.31  3.27   301.7    309      -
DEMO SCENE    45.0  32.6    22.2     27      -
SCORE (GEOMETRIC MEAN OF FPS) 8.91

DOS DETAILS  CPU 134 MHZ  MS PER FRAME
SCENE           IN  DRAW   PAL   VGA  SND%  70HZ
OSCILLOSCOPE   2.7  30.2   8.1   1.0  11.8  20.4
SPECTRUM 2D    6.9  20.8   8.5   1.2  12.2  21.9
SPECTRUM 3D    7.6  24.6   7.1   1.0  11.7  20.2
MANDELBROT     3.11113.6  38.3   1.1  11.2   0.9
CUBE           9.5 183.9   9.1   1.2  11.7   4.8
VOXEL          3.3 238.7   7.6   1.0  11.5   3.9
LAKE          10.4 280.8   9.4   1.2  11.6   3.2
DEMO SCENE     1.4  12.3   7.5   1.0  12.1  33.6
CUBE DRAW: FACES  47.8  MANDELBROT 114.4  FILL  17.0
```

### Der Haswell mit HD Audio: Core i7-4770 unter FreeDOS, 44,1 kHz (Modus 13h)

```
RUSTRACKER BENCHMARK  15 S PER SCENE  320 X 200
SCENE          FPS   MIN      MS    1ST  PIC/S
OSCILLOSCOPE 459.5 454.9     2.2      3      -
SPECTRUM 2D  485.4 480.3     2.1      2      -
SPECTRUM 3D  391.6 390.0     2.6      2      -
MANDELBROT    61.7  52.0    16.2      6   23.5
CUBE         227.1 214.5     4.4      4  119.2
VOXEL        198.7 192.6     5.0      4   43.8
LAKE         233.9 232.9     4.3      4      -
DEMO SCENE   503.2 492.8     2.0      2      -
SCORE (GEOMETRIC MEAN OF FPS) 270.4

DOS DETAILS  CPU 3392 MHZ  MS PER FRAME
SCENE           IN  DRAW   PAL   VGA  SND%  70HZ
OSCILLOSCOPE   0.0   0.2   0.1   1.8   0.2  70.1
SPECTRUM 2D    0.0   0.1   0.1   1.8   0.2  70.1
SPECTRUM 3D    0.0   0.6   0.1   1.9   0.2  70.1
MANDELBROT     0.0  13.9   0.3   1.9   0.2  39.8
CUBE           0.0   2.4   0.1   1.8   0.2  70.1
VOXEL          0.0   3.0   0.1   1.9   0.2  70.1
LAKE           0.0   2.2   0.2   1.9   0.2  70.1
DEMO SCENE     0.0   0.1   0.1   1.8   0.2  70.1
CUBE DRAW: FACES   0.7  MANDELBROT   1.5  FILL   0.2
```

### Der Haswell, erster Lauf ohne Ton (Voxel und See vermutlich im feinen Modus)

```
RUSTRACKER BENCHMARK  15 S PER SCENE  320 X 200
SCENE          FPS   MIN      MS    1ST  PIC/S
OSCILLOSCOPE 465.5 458.5     2.1      3      -
SPECTRUM 2D  496.6 494.9     2.0      2      -
SPECTRUM 3D  433.6 431.3     2.3      2      -
MANDELBROT    61.4  53.5    16.3      6   22.0
CUBE         235.9 209.5     4.2      4  126.9
VOXEL        111.7 110.1     9.0      8   25.5
LAKE         111.2 110.6     9.0      9      -
DEMO SCENE   502.0 491.6     2.0      2      -
SCORE (GEOMETRIC MEAN OF FPS) 234.2

DOS DETAILS  CPU 3392 MHZ  MS PER FRAME
SCENE           IN  DRAW   PAL   VGA  SND%  70HZ
OSCILLOSCOPE   0.0   0.2   0.1   1.8   0.1  70.1
SPECTRUM 2D    0.0   0.1   0.1   1.8   0.1  70.1
SPECTRUM 3D    0.0   0.3   0.1   1.8   0.1  70.1
MANDELBROT     0.0  14.0   0.3   1.9   0.1  39.7
CUBE           0.0   2.2   0.1   1.9   0.1  70.1
VOXEL          0.0   6.8   0.2   1.9   0.1  70.1
LAKE           0.0   6.9   0.2   1.9   0.1  70.1
DEMO SCENE     0.0   0.1   0.1   1.8   0.1  70.1
CUBE DRAW: FACES   0.6  MANDELBROT   1.5  FILL   0.2
```

### Der Haswell unter UEFI: erste Fassung von BOOTX64.EFI, HD Audio mit 44,1 kHz, 640 × 480 (Bild zweifach vergrößert)

```
RUSTRACKER BENCHMARK  15 S PER SCENE  320 X 200
SCENE          FPS   MIN      MS    1ST  PIC/S
OSCILLOSCOPE  4404  4050     0.2      6      -
SPECTRUM 2D   5219  5089     0.2      0      -
SPECTRUM 3D  483.2 394.7     2.1      5      -
MANDELBROT    53.7  43.8    18.6     15   38.2
CUBE         230.7 184.7     4.3      6   55.3
VOXEL        214.6 137.5     4.7      1   52.1
LAKE         135.0 129.7     7.4      7      -
DEMO SCENE    5529  2797     0.2      2      -
SCORE (GEOMETRIC MEAN OF FPS) 620.7

UEFI DETAILS  CPU 3392 MHZ  MS PER FRAME
SCENE           IN  DRAW   PAL   VGA  SND%  70HZ
OSCILLOSCOPE   0.0   0.1   0.1   0.0   0.2  70.1
SPECTRUM 2D    0.0   0.1   0.1   0.0   0.2  70.1
SPECTRUM 3D    0.0   0.2   0.1   1.8   0.1  70.1
MANDELBROT     0.0  10.4   0.1   8.2   0.1  37.9
CUBE           0.0   1.6   0.1   2.6   0.1  70.1
VOXEL          0.0   1.8   0.1   2.7   0.1  70.1
LAKE           0.0   1.1   0.1   6.2   0.1  70.1
DEMO SCENE     0.0   0.0   0.1   0.1   0.1  70.1
CUBE DRAW: FACES   0.4  MANDELBROT   1.2  FILL   0.1
```

### Der Haswell unter UEFI in Full HD: 1920 × 1080, Framebuffer noch ungepuffert

```
RUSTRACKER BENCHMARK  15 S PER SCENE  1920 X 1080
SCENE          FPS   MIN      MS    1ST  PIC/S
OSCILLOSCOPE  73.7  36.7    13.6     54      -
SPECTRUM 2D   84.5  38.4    11.8     10      -
SPECTRUM 3D   43.0  39.7    23.3     37      -
MANDELBROT    14.4  13.0    69.6     78   2.86
CUBE          26.3  25.5    38.0     50   8.00
VOXEL         28.6  22.2    34.9     42   2.53
LAKE          20.6  19.5    48.6     50      -
DEMO SCENE    69.8  53.8    14.3     39      -
SCORE (GEOMETRIC MEAN OF FPS) 37.8

UEFI DETAILS  CPU 3392 MHZ  MS PER FRAME
SCENE           IN  DRAW   PAL   VGA  SND%  70HZ
OSCILLOSCOPE   0.0   1.4   1.9  10.3   0.2  51.1
SPECTRUM 2D    0.0   3.2   1.9   6.7   0.2  59.5
SPECTRUM 3D    0.1   2.2   1.8  19.3   0.2  43.0
MANDELBROT     0.0  22.2   1.6  45.8   0.2  14.4
CUBE           0.1  10.7   1.7  25.5   0.2  26.3
VOXEL          0.0  11.6   1.7  21.5   0.2  28.5
LAKE           0.1   8.4   1.6  38.6   0.2  20.6
DEMO SCENE     0.0   1.0   1.8  11.5   0.2  58.9
CUBE DRAW: FACES   1.2  MANDELBROT   6.4  FILL   2.5
```

### Der Haswell unter DOS, nach der Aufteilung in `dos/dos.rs` und `dos/play.rs`

```
RUSTRACKER BENCHMARK  15 S PER SCENE  320 X 200
SCENE          FPS   MIN      MS    1ST  PIC/S
OSCILLOSCOPE 460.9 455.6     2.2      3      -
SPECTRUM 2D  486.6 480.8     2.1      3      -
SPECTRUM 3D  392.3 390.3     2.5      4      -
MANDELBROT    61.5  52.6    16.3      6   23.5
CUBE         227.3 215.5     4.4      4  119.4
VOXEL        198.1 191.6     5.0      5   43.7
LAKE         233.3 231.8     4.3      4      -
DEMO SCENE   504.2 494.5     2.0      2      -
SCORE (GEOMETRIC MEAN OF FPS) 270.5

DOS DETAILS  CPU 3392 MHZ  MS PER FRAME
SCENE           IN  DRAW   PAL   VGA  SND%  70HZ
OSCILLOSCOPE   0.0   0.2   0.1   1.8   0.2  70.1
SPECTRUM 2D    0.0   0.1   0.1   1.8   0.2  70.1
SPECTRUM 3D    0.0   0.6   0.1   1.9   0.2  70.1
MANDELBROT     0.0  14.0   0.3   1.9   0.2  39.8
CUBE           0.0   2.4   0.1   1.8   0.2  70.1
VOXEL          0.0   3.0   0.1   1.9   0.2  70.1
LAKE           0.0   2.2   0.1   1.9   0.2  70.1
DEMO SCENE     0.0   0.1   0.1   1.8   0.2  70.1
CUBE DRAW: FACES   0.7  MANDELBROT   1.5  FILL   0.2
```

Die Grafiken in diesem Dokument erzeugt `python3 tools/bench_charts.py` aus den Messungen 1 bis 7.
