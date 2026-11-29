# Das MOD-Format und der Replayer

Dieses Dokument erklärt, wie ein ProTracker-Modul aufgebaut ist und wie der Replayer des
Rustrackers (`src/replayer.rs`) daraus Klang macht: Datei, Patterns, Perioden, Ticks, die
Effektbefehle und das Mischen. Es richtet sich an alle, die den Code lesen oder selbst einen
MOD-Player schreiben wollen.

## Woher das Format kommt

1987 erschien auf dem Amiga der *Ultimate Soundtracker* von Karsten Obarski, später folgten
NoiseTracker und ProTracker. Sie nutzten den Soundchip des Amiga, „Paula“: vier Kanäle, die
jeweils 8-Bit-Samples direkt aus dem Speicher abspielen, mit einstellbarer Tonhöhe und
Lautstärke, zwei Kanäle links, zwei rechts. Ein Modul (`.mod`) enthält alles, was zum Abspielen
nötig ist, in einer einzigen Datei: die Samples (die „Instrumente“) und die Noten, in
Rastern („Patterns“) angeordnet. Es ist also eher ein kleines Programm für den Soundchip als
eine Aufnahme.

Weil die Notenwerte direkt die Register von Paula beschreiben, versteht man das Format am
besten, wenn man sich die Hardware dazudenkt.

---

## Aufbau der Datei

Alle Zahlen mit mehr als einem Byte stehen im Big-Endian-Format (höherwertiges Byte zuerst),
wie es der 68000-Prozessor des Amiga erwartet.

| Offset | Länge | Inhalt |
|---|---|---|
| 0 | 20 | Titel des Songs (ASCII, mit Nullen aufgefüllt) |
| 20 | 31 × 30 | Kopf der 31 Samples (siehe unten) |
| 950 | 1 | Songlänge: Zahl der benutzten Einträge in der Order-Liste (1–128) |
| 951 | 1 | Neustart-Position (bei vielen Trackern 127 oder unbenutzt) |
| 952 | 128 | Order-Liste: Pattern-Nummer für jede Song-Position |
| 1080 | 4 | Kennung, zum Beispiel `M.K.` |
| 1084 | n × 64 × Kanäle × 4 | Patterns |
| danach | | Sample-Daten, ein Sample nach dem anderen |

Der Kopf eines Samples (30 Bytes):

| Offset | Länge | Inhalt |
|---|---|---|
| 0 | 22 | Name (oft für Grüße und Kommentare benutzt) |
| 22 | 2 | Länge in Worten (×2 = Bytes) |
| 24 | 1 | Feinstimmung (unteres Halbbyte, −8 … +7) |
| 25 | 1 | Lautstärke 0–64 |
| 26 | 2 | Beginn der Schleife in Worten |
| 28 | 2 | Länge der Schleife in Worten (1 oder 0 = keine Schleife) |

Die Sample-Daten sind vorzeichenbehaftete 8-Bit-Werte (−128 … +127), ohne jede Komprimierung.

**Die Kennung** bei Offset 1080 sagt, wie viele Kanäle das Modul hat. `M.K.` (die Initialen
von Mahoney & Kaktus, die den NoiseTracker geschrieben haben), `M!K!`, `FLT4` oder `4CHN`
bedeuten vier Kanäle, `6CHN` sechs, `8CHN`, `FLT8` oder `OCTA` acht, `xxCH` beliebig viele.
`channels_from_tag` kennt alle diese Varianten. Fehlt eine gültige Kennung, ist es ein altes
Soundtracker-Modul mit nur 15 Samples und vier Kanälen; dann verschieben sich alle Offsets ab 20
entsprechend (Songlänge bei 470, Patterns ab 600).

**Wie viele Patterns** es gibt, steht nirgends. Man nimmt die größte Nummer in der Order-Liste
plus eins, und zwar über alle 128 Einträge, nicht nur über die benutzten. Daraus folgt, wo die
Sample-Daten beginnen.

Der Replayer kopiert die Datei nicht und wandelt nichts um: `Player::load` merkt sich nur einen
Zeiger auf die Bytes und liest Patterns und Samples später direkt von dort. Ist die Datei kürzer,
als die Köpfe versprechen, werden die Samples gekürzt (`SampleInfo::read`); ein Test füttert den
Replayer mit abgeschnittenen und zufälligen Dateien und prüft, dass nichts abstürzt.

---

## Patterns und Zellen

Ein Pattern hat 64 Zeilen. Jede Zeile hat eine Zelle pro Kanal, jede Zelle vier Bytes:

```
Byte 0          Byte 1          Byte 2          Byte 3
7654 3210       7654 3210       7654 3210       7654 3210
ssss pppp       pppp pppp       ssss eeee       xxxx yyyy
 │     └──────────┘              │     │         └───┬───┘
 │   Periode (12 Bit)            │   Effekt        Parameter
 └─ Sample, oberes Halbbyte      └─ Sample, unteres Halbbyte
```

Die Sample-Nummer ist auf zwei Bytes verteilt, ein Überbleibsel aus der Zeit mit 15 Samples,
als ein Halbbyte reichte. `Cell::decode` setzt die Teile wieder zusammen. Ein Beispiel:

```
01 AC 1C 20   →  Sample 1, Periode 0x1AC = 428 (C-2), Effekt C, Parameter 0x20
                 im Tracker: C-2 01 C20  ("C-2 mit Sample 1, Lautstärke 32")
```

Eine leere Zelle (alles 0) heißt: nichts Neues, der Kanal spielt weiter, was er spielt.

**Die Order-Liste** bestimmt die Reihenfolge der Patterns. Ein Song mit der Liste
`0 1 1 2 3` spielt Pattern 0, zweimal Pattern 1, dann 2 und 3. Wiederholte Teile kosten so
keinen Speicher. Die Seitenleiste des Rustrackers zeigt genau diese Liste.

---

## Perioden: wie hoch ein Ton klingt

Die Tonhöhe steht nicht als Note in der Datei, sondern als **Periode**: wie viele Takte des
Amiga-Systemtakts zwischen zwei Samples vergehen. Paula liest bei Periode p alle p Takte das
nächste Byte; mit dem PAL-Takt von 3 546 894,6 Hz ergibt sich die Abspielrate

```
Abspielrate = 7 093 789,2 / (2 · Periode)  Hz
```

Für C-2 mit Periode 428 sind das 8287 Hz. Ein Sample, das mit 8287 Hz aufgenommen wurde, klingt
bei C-2 also in seiner Originaltonhöhe. Kleinere Periode heißt schneller lesen und höherer Ton.

ProTracker kennt drei Oktaven, C-1 (Periode 856) bis B-3 (Periode 113). Jeder Halbton
verkleinert die Periode um den Faktor 2^(1/12), also um rund 5,6 %. Die Tabelle
`BASE_PERIODS` enthält die 36 Werte, so gerundet, wie ProTracker sie benutzt.

**Die Feinstimmung** eines Samples (−8 … +7, in Achteln eines Halbtons) verschiebt alle Noten
etwas. ProTracker hat dafür 16 Tabellen, `FT_PERIODS` enthält sie alle. Der Replayer sucht zu
der Periode in der Zelle die nächstgelegene Note (`nearest_note`) und nimmt dann deren Periode
aus der Tabelle der Feinstimmung des Samples (`ft_period`).

**Im Mischer** wird daraus eine Schrittweite: Um wie viele Samples rückt der Lesekopf pro
ausgegebenem Sample vor?

```
Schritt = 7 093 789,2 / (2 · Periode) / Ausgaberate
```

Bei C-2 und 44,1 kHz sind das 0,188 Samples. Der Lesekopf (`Channel::pos`) hat deshalb einen
Nachkommaanteil, und zwischen zwei Samples wird interpoliert (siehe Mischen).

---

## Zeit: Ticks, Speed und Tempo

Ein Tracker spielt Zeile für Zeile, aber nicht in einem festen Takt. Jede Zeile besteht aus
**Ticks**. Auf dem Amiga war ein Tick ursprünglich ein Bildwechsel des Fernsehers, 50 pro
Sekunde in Europa.

- **Speed** = Ticks pro Zeile, Standard 6.
- **Tempo** in BPM, Standard 125. Ein Tick dauert 2,5 / Tempo Sekunden; bei 125 sind das 20 ms,
  genau die 50 Hz des PAL-Fernsehers.

Bei den Standardwerten dauert eine Zeile also 6 × 20 ms = 120 ms. Weil die meisten Songs einen
Schlag auf vier Zeilen legen, ergibt das 480 ms pro Schlag, also 125 Schläge pro Minute: Daher
kommt die Bezeichnung BPM. Der Effekt `Fxx` stellt beides um (siehe unten).

Im Replayer rechnet `next_tick` aus, wie viele Ausgabe-Samples ein Tick dauert
(Abtastrate · 2,5 / Tempo, bei 44,1 kHz und Tempo 125 genau 882). Der Bruchteil wird
mitgeführt (`tick_frac`), damit sich keine Rundungsfehler aufsummieren. `render` mischt immer bis
zum Ende des laufenden Ticks und ruft dann `do_tick` für den nächsten auf.

**Tick 0 und die anderen.** Das ist der Schlüssel zu den Effekten:

- Auf **Tick 0** einer Zeile (`play_row`) liest der Replayer die Zellen, startet neue Noten,
  übernimmt Samples und Lautstärken und führt die Effekte aus, die einmal pro Zeile wirken
  (`row_effect`, `global_effect`).
- Auf **den Ticks danach** (`tick_effects`) laufen die Effekte, die sich über die Zeile
  entwickeln: Slides, Vibrato, Arpeggio und so weiter (`tick_effect`).

Ein Slide `1xx` mit Speed 6 wirkt also fünfmal pro Zeile, nicht sechsmal. Genau so hat
ProTracker es gemacht, und Musiker haben ihre Werte darauf abgestimmt.

**Grundwert und Ausgabewert.** Jeder Kanal hat eine Periode und eine Lautstärke (`period`,
`volume`) und dazu die Werte, die der Mischer in diesem Tick tatsächlich benutzt (`out_period`,
`out_volume`). Vibrato, Tremolo und Arpeggio verändern nur die Ausgabewerte; nach dem Effekt
klingt die Note wieder in ihrer eigenen Höhe. Slides dagegen verändern den Grundwert dauerhaft.

---

## Die Effektbefehle

Jede Zelle kann einen Effekt tragen: eine Ziffer 0–F und einen Parameter `xy` (zwei Halbbytes)
oder `xx` (ein Byte). In der Tabelle steht, wann der Replayer ihn ausführt und was er tut.

| Befehl | Name | Wann | Was |
|---|---|---|---|
| `0xy` | Arpeggio | Ticks 1… | Wechselt jeden Tick zwischen Note, Note + x und Note + y Halbtönen (Tick mod 3). So klingen „Akkorde“ auf einem Kanal, der typische Chiptune-Klang. `000` ist kein Effekt. |
| `1xx` | Portamento hoch | Ticks 1… | Periode um xx pro Tick kleiner (Ton höher), höchstens bis 113 (B-3). |
| `2xx` | Portamento runter | Ticks 1… | Periode um xx pro Tick größer (Ton tiefer), höchstens bis 856 (C-1). |
| `3xx` | Tone Portamento | Ticks 1… | Gleitet mit Geschwindigkeit xx zur Note in der Zelle, statt sie neu anzuschlagen. xx = 0 nimmt die letzte Geschwindigkeit. |
| `4xy` | Vibrato | Ticks 1… | Schwankt die Tonhöhe mit Geschwindigkeit x und Tiefe y (0 = letzter Wert). |
| `5xy` | Tone Portamento + Lautstärke | Ticks 1… | Gleiten wie `300` weiter, dazu Lautstärke-Slide wie `Axy`. |
| `6xy` | Vibrato + Lautstärke | Ticks 1… | Vibrato wie `400` weiter, dazu Lautstärke-Slide wie `Axy`. |
| `7xy` | Tremolo | Ticks 1… | Wie Vibrato, aber für die Lautstärke. |
| `8xx` | Panorama | Tick 0 | Stereoposition 00 (links) bis FF (rechts). Kein ProTracker-Befehl, aber in vielen PC-Modulen üblich. |
| `9xx` | Sample-Offset | Tick 0 | Startet das Sample nicht am Anfang, sondern bei xx × 256 Bytes. 00 = letzter Wert. |
| `Axy` | Lautstärke-Slide | Ticks 1… | Lautstärke pro Tick um x lauter oder, wenn x = 0, um y leiser. |
| `Bxx` | Sprung | Tick 0 | Nach dieser Zeile weiter an Song-Position xx. |
| `Cxx` | Lautstärke | Tick 0 | Lautstärke auf xx (höchstens 64). |
| `Dxy` | Pattern-Abbruch | Tick 0 | Nach dieser Zeile weiter in der nächsten Position, Zeile x·10 + y (dezimal gemeint!). |
| `E1x` | Fein hoch | Tick 0 | Periode einmal um x kleiner. |
| `E2x` | Fein runter | Tick 0 | Periode einmal um x größer. |
| `E4x` | Vibrato-Welle | Tick 0 | 0 Sinus, 1 Sägezahn, 2 Rechteck; +4: Welle beim nächsten Ton nicht neu beginnen. |
| `E5x` | Feinstimmung | Tick 0 | Feinstimmung für diese Note. |
| `E6x` | Pattern-Schleife | Tick 0 | `E60` merkt sich die Zeile, `E6x` springt x-mal dorthin zurück. |
| `E7x` | Tremolo-Welle | Tick 0 | Wie `E4x` für das Tremolo. |
| `E9x` | Retrigger | Ticks 1… | Schlägt die Note alle x Ticks neu an (Wirbel auf der Snare). |
| `EAx` | Fein lauter | Tick 0 | Lautstärke einmal um x höher. |
| `EBx` | Fein leiser | Tick 0 | Lautstärke einmal um x niedriger. |
| `ECx` | Note abschneiden | Tick x | Lautstärke auf 0. |
| `EDx` | Note verzögern | Tick x | Die Note der Zelle beginnt erst auf Tick x (Swing, Echos). |
| `EEx` | Pattern-Pause | Zeilenende | Wiederholt die Zeile x-mal ohne neue Noten, die Effekte laufen weiter. |
| `Fxx` | Speed/Tempo | Tick 0 | xx < 32: Speed (Ticks pro Zeile), sonst Tempo in BPM. `F00` wird ignoriert. |

Nicht umgesetzt sind `E0x` (das Tiefpassfilter des Amiga, die „LED“), `E3x` (Glissando, also
Portamento in Halbtonschritten), `E8x` (in ProTracker nicht belegt, in manchen anderen Trackern
ein Panorama-Befehl) und `EFx`
(„Funk Repeat“, verändert das Sample im Speicher). Sie kommen in Modulen selten vor und werden
ignoriert.

### Ein paar Einzelheiten

**Arpeggio** (`arpeggio`) sucht zur aktuellen Periode die Note und nimmt aus der Tabelle der
Feinstimmung die Periode einige Halbtöne höher. Tick 0, 3, 6 … spielen die Note, Tick 1, 4, 7 …
die Note + x, Tick 2, 5, 8 … die Note + y.

**Vibrato und Tremolo** (`vibrato`, `tremolo`) lesen eine Welle mit 64 Schritten
(`wave_value`): eine Sinustabelle mit 32 Werten (`SINE`, positive Halbwelle, gespiegelt), einen
Sägezahn oder ein Rechteck, jeweils ±255. Die Position rückt pro Tick um die Geschwindigkeit vor.
Das Vibrato verschiebt die Periode um Welle · Tiefe / 128, das Tremolo die Lautstärke um
Welle · Tiefe / 64. Eine neue Note setzt die Welle wieder auf den Anfang, außer bei Wellenform 4–7.

**Tone Portamento** (`3xx`) ist der einzige Effekt, bei dem eine Note in der Zelle *nicht*
angeschlagen wird: `trigger` merkt sie sich als Ziel (`target`), und `tone_porta` bewegt die
Periode Tick für Tick dorthin, ohne darüber hinauszuschießen.

**Sprünge** (`Bxx`, `Dxy`, `E6x`) wirken nicht sofort, sondern am Ende der Zeile (`end_row`). So
spielt die Zeile mit dem Sprung noch vollständig. `Bxx` und `Dxy` in derselben Zeile ergeben
„Position xx, Zeile y“. Die Pattern-Schleife merkt sich ihre Startzeile pro Kanal, wie in
ProTracker; bei einem Wechsel der Position werden alle Schleifen zurückgesetzt.

**Das Ende des Songs** ist erreicht, wenn die Position über die Songlänge hinausläuft. Dann geht
es an der Neustart-Position weiter, und `loops` zählt mit. Die Weboberfläche nutzt das, um das
Ende zu erkennen (oder mit „Loop“ weiterzuspielen).

---

## Das Mischen

Für jeden Kanal und jedes Ausgabe-Sample macht `mix_channel`:

1. **Lautstärke angleichen:** Die tatsächlich benutzte Lautstärke (`gain`) läuft pro Sample um
   2 % des Abstands auf den Zielwert zu. Ohne diese Rampe würde jede Lautstärkeänderung und jedes
   Notenende knacken, weil der Wert schlagartig springt. Ist ein Kanal verstummt und die Rampe
   fast bei null, hört er auf.
2. **Sample lesen und interpolieren:** Zwischen den Samples an Position ⌊pos⌋ und ⌊pos⌋+1 wird
   linear interpoliert (`sample_at`). Bei einer Schleife ist der Nachbar des letzten Samples der
   Anfang der Schleife, damit die Naht nicht knackt. Paula selbst hat nicht interpoliert, sondern
   jedes Sample bis zum nächsten gehalten; das klingt rauer. Die Interpolation ist eine bewusste
   Abweichung zugunsten eines saubereren Klangs.
3. **Ausgeben:** Der Wert geht einmal in den Puffer des Kanals (für Oszilloskop und Anzeige) und
   mit den Panorama-Faktoren in die linke und rechte Summe.
4. **Weiterrücken:** `advance` erhöht die Position um den Schritt. Bei einer Schleife springt sie
   zurück, sobald sie das Ende erreicht; ohne Schleife ist der Kanal danach still.

**Stereo.** Wie auf dem Amiga liegen die Kanäle 1 und 4 links, 2 und 3 rechts (und so weiter
für mehr Kanäle). Hart getrennt klingt das im Kopfhörer unangenehm, deshalb gibt es die
**Stereo-Trennung** (`separation`, Standard 0,6, im Browser der Regler „Stereo“): Ein Kanal liegt
bei 0,5 + (Panorama − 0,5) · Trennung, also bei 0,2 oder 0,8 statt bei 0 oder 1.

**Lautstärke insgesamt.** Ein Sample-Wert von ±128 wird zu ±1,0, mal Kanal-Lautstärke (0–64 →
0–1), mal Panorama, mal `gain` (0,5). Bei vier Kanälen bleibt die Summe so meist unter 1,0. Die
Weboberfläche gibt die Gleitkommawerte direkt an den Browser.

**Zwei Mischer.** Für den Browser rechnet der Mischer in Gleitkomma. Für die DOS-Edition gibt es
einen zweiten in ganzen Zahlen (`render_int`), der dieselben Schritte in Festkomma macht, weil die
x87-FPU des Pentium beim Umwandeln von Gleitkomma in ganze Zahlen sehr langsam ist. Wie es dazu
kam und wie genau die beiden übereinstimmen, steht in [PENTIUM.md](PENTIUM.md).

---

## So spielt der Browser ab

- `www/worklet.js` lädt `modplayer.wasm` in einem AudioWorklet, also im Audio-Thread des
  Browsers, und ruft für jeden Block `mp_render` auf.
- Alle 1024 Frames schickt es dem Haupt-Thread eine Nachricht mit den Kanalsignalen, der Summe,
  dem Spektrum (siehe [FFT.md](FFT.md)) und der Position des Replayers (Position, Zeile, Pattern,
  Speed, Tempo).
- Die Anzeige zeigt jede Nachricht erst, wenn ihr Klang zu hören ist. Dafür addiert sie die
  Ausgabelatenz des Browsers, damit Bild und Ton zusammenpassen.

## Eigene Songs

Die beiden eigenen Songs „Orbitalfunk“ und „November Static“ entstehen aus Python-Skripten in
`songs/`. Diese synthetisieren die Samples mit numpy (harmonische Schleifen, Formanten, Rauschen)
und schreiben die Patterns Byte für Byte in eine MOD-Datei. Die Skripte sind damit auch ein
zweites, unabhängiges Beispiel dafür, wie das Format aufgebaut ist.

## Zum Weiterlesen

- `src/replayer.rs`: der ganze Replayer, ohne Standardbibliothek in rund 1400 Zeilen.
- `cargo test`: Tests für das Parsen, Abspielen, kaputte Dateien und die Notentabelle.
- Beschreibungen des ProTracker-Formats und seiner Effekte gibt es in vielen Fassungen im Netz,
  oft als Textdateien aus den 90ern. Sie unterscheiden sich in Details, weil sich die Tracker
  selbst in Details unterschieden haben; der Replayer folgt im Zweifel ProTracker.
