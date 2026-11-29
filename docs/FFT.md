# Die FFT und die Spektrum-Ansichten

Die Spektrum-Ansichten zeigen, welche Frequenzen in der Musik gerade wie laut sind: Balken für
Bass, Mitten und Höhen, ein mitlaufendes Spektrogramm und die letzten vier Sekunden als
3D-Gebirge. Dahinter steckt die schnelle Fourier-Transformation (FFT). Dieses Dokument erklärt,
was sie tut, wie sie in `src/fft.rs` ohne Standardbibliothek umgesetzt ist und wie aus ihrem
Ergebnis die Bilder werden.

---

## Die Idee: ein Signal als Summe von Schwingungen

Jedes Stück Klang lässt sich als Summe von Sinusschwingungen verschiedener Frequenzen
schreiben, jede mit eigener Stärke und Phase. Die Fourier-Transformation findet diese
Zerlegung. Für ein Stück aus N Abtastwerten x[0] … x[N−1] ist das die **diskrete
Fourier-Transformation** (DFT):

$$X[k] = \sum_{n=0}^{N-1} x[n] \cdot e^{-2\pi i \, k n / N}, \qquad k = 0 \ldots N-1$$

Man kann sich jede Zeile so vorstellen: Man multipliziert das Signal mit einer Kosinus- und
einer Sinusschwingung, die genau k-mal in das Stück passt, und summiert. Steckt diese Frequenz im
Signal, schwingen beide im Gleichtakt, und die Summe wird groß; sonst heben sich die Produkte
gegenseitig auf. Der Betrag von X[k] ist die Stärke der Frequenz, der Winkel ihre Phase.

**Welche Frequenz gehört zu k?** Bei der Abtastrate f_s ist das

$$f_k = k \cdot \frac{f_s}{N}$$

Für ein reelles Signal (Musik ist reell) sind nur k = 0 … N/2 interessant; die obere Hälfte ist
gespiegelt. Aus 4096 Abtastwerten werden also 2049 Frequenzwerte, die **Bins**, von 0 Hz bis zur
halben Abtastrate.

**Auflösung gegen Reaktionszeit.** Der Abstand zweier Bins ist f_s / N, und das Stück dauert
N / f_s. Beides hängt zusammen:

| N bei 44,1 kHz | Abstand der Bins | Länge des Stücks |
|---|---|---|
| 1024 | 43 Hz | 23 ms |
| 2048 | 21,5 Hz | 46 ms |
| **4096** | **10,8 Hz** | **93 ms** |
| 8192 | 5,4 Hz | 186 ms |

Feine Frequenzen brauchen ein langes Stück, und ein langes Stück reagiert träge. Der Rustracker
nimmt 4096: Im Bass liegen die Noten nur wenige Hertz auseinander (A1 bei 55 Hz, A#1 bei
58 Hz), und 93 ms sind kurz genug, dass die Balken im Takt springen. Selbst 10,8 Hz sind im Bass
noch grob; dazu mehr bei der Anzeige der stärksten Frequenz.

---

## Warum „schnell“: der Cooley-Tukey-Algorithmus

Direkt nach der Formel braucht die DFT N² Multiplikationen, für N = 4096 also fast
17 Millionen, und das 43-mal pro Sekunde. Die FFT kommt mit rund 680-mal weniger aus. Die Idee
stammt von Cooley und Tukey (1965, im Kern schon bei Gauß):

Man teilt das Signal in die Werte mit geradem und mit ungeradem Index. Jede Hälfte ist ein
Signal der Länge N/2 mit eigener DFT, E[k] und O[k]. Daraus setzt sich die ganze DFT zusammen:

$$X[k] = E[k] + W^k \cdot O[k], \qquad X[k + N/2] = E[k] - W^k \cdot O[k], \qquad W = e^{-2\pi i / N}$$

Eine DFT der Länge N kostet so zwei der Länge N/2 plus N/2 Multiplikationen mit den
**Drehfaktoren** W^k („Twiddle-Faktoren“). Teilt man immer weiter, bis nur noch Stücke der
Länge 1 übrig sind (deren DFT ist der Wert selbst), braucht man log₂ N Stufen mit je N/2 dieser
Verknüpfungen. Wegen ihrer Form im Datenflussdiagramm heißen sie **Schmetterlinge**
(Butterflies). Für N = 4096 sind das 12 Stufen mit je 2048 Schmetterlingen, zusammen 24 576
komplexe Multiplikationen statt 16,8 Millionen.

### Die Umsetzung in `src/fft.rs`

Die Datei setzt die iterative Form um (Radix 2, „Decimation in Time“) und arbeitet in place auf
zwei Arrays `re` und `im`. Ein Aufruf von `analyse_ring` macht vier Schritte:

**1. Vorbereiten** (`setup`, nur einmal pro Größe): Die Drehfaktoren cos(2πk/N) und
sin(2πk/N) für k < N/2 kommen in Tabellen, ebenso das Hann-Fenster (siehe unten). Sinus und
Kosinus stammen aus `src/math.rs`, als Taylor-Reihen, weil der Code ohne Standardbibliothek
auskommt.

**2. Laden** (`load_ring`): die neuesten N Werte aus dem Ringpuffer, jeweils mal Fenster; der
Imaginärteil ist null.

**3. Umsortieren** (`bit_reverse`): Wenn man das Teilen in gerade und ungerade bis zum Ende
denkt, landet der Wert mit Index n an der Stelle, deren Binärzahl die gespiegelte von n ist. Bei
N = 8 tauschen also 1 (001) und 4 (100), 3 (011) und 6 (110); 0, 2, 5 und 7 bleiben stehen. Die
iterative FFT sortiert deshalb einmal am Anfang um und kann danach von kleinen zu großen Stücken
arbeiten.

**4. Die Stufen** (`transform`, `butterflies`): Für die Stücklängen 2, 4, 8 … N werden alle
Schmetterlinge berechnet. Bei Stücklänge `len` braucht der Schmetterling k den Drehfaktor
W_len^k, und der steht in der Tabelle für N an Stelle k · N/len:

```rust
fn butterfly(&mut self, a: usize, b: usize, tw: usize) {
    let wr = self.tw_cos[tw];
    let wi = 0.0 - self.tw_sin[tw];              // e^(-iφ) = cos φ - i sin φ
    let xr = self.re[b] * wr - self.im[b] * wi;  // x = W · O
    let xi = self.re[b] * wi + self.im[b] * wr;
    self.re[b] = self.re[a] - xr;                // X[k + len/2] = E - x
    self.im[b] = self.im[a] - xi;
    self.re[a] += xr;                            // X[k]         = E + x
    self.im[a] += xi;
}
```

**5. Leistung** (`compute_power`): Für jeden Bin k = 0 … N/2 das Betragsquadrat, so skaliert,
dass eine Sinusschwingung mit voller Lautstärke etwa 1,0 ergibt. Gespeichert wird die Leistung
(Amplitude²), nicht die Amplitude; das spart die Wurzel, und die Anzeige rechnet ohnehin in
Dezibel.

Getestet wird die FFT gegen die DFT nach Formel (`matches_naive_dft`: 256 Punkte, alle Bins
stimmen auf 0,001 genau) und mit einem Sinus, der in seinem Bin landen muss
(`sine_lands_in_its_bin`).

---

## Das Fenster

Die DFT tut so, als wiederhole sich das Stück endlos. Musik tut das nicht: Am Ende des Stücks
springt das Signal meist auf einen ganz anderen Wert als am Anfang. Dieser Sprung erscheint im
Spektrum als Rauschen über alle Frequenzen. Ein reiner Ton zeigt sich dann nicht als schmale
Spitze, sondern verschmiert über viele Bins („Leakage“).

Abhilfe ist ein **Fenster**: Man blendet das Stück zu den Rändern hin weich aus. Der Rustracker
nimmt das Hann-Fenster:

$$w[n] = 0{,}5 - 0{,}5 \cdot \cos\left(\frac{2\pi n}{N}\right)$$

Es beginnt und endet bei null und ist in der Mitte eins. Der Preis: Eine Spitze wird doppelt so
breit wie ohne Fenster (sie belegt etwa vier statt zwei Bins), und die Werte am Rand zählen
weniger. Weil das Fenster im Mittel nur
0,5 ist, gleicht `compute_power` das mit dem Faktor 4/N aus (2/N für die Amplitude, dazu der
Kehrwert des mittleren Fensters).

---

## Von der Musik zum Spektrum

```
Mischer ──1024 Frames──> Ringpuffer (4096 Mono-Werte) ──> FFT ──> 2049 Leistungswerte
   (AudioWorklet)            api.rs: push_mono          fft.rs        api.rs: mp_spectrum
```

- **Ringpuffer:** Nach jedem Block von 1024 Frames legt `mp_render` den Mittelwert aus linkem und
  rechtem Kanal in einen Ringpuffer mit den letzten 4096 Werten (`push_mono`).
- **Überlappung:** Das AudioWorklet ruft danach `mp_spectrum(4096)` auf. Jede FFT sieht also die
  letzten 93 ms, und weil alle 1024 Frames eine neue kommt, überlappen sich aufeinanderfolgende
  Fenster zu 75 %. Das ergibt 43 Spektren pro Sekunde, flüssig genug für die Anzeige, ohne dass
  ein Ereignis zwischen zwei Fenstern verloren geht.
- **Ankunft:** Die 2049 Werte reisen mit der Nachricht des Worklets zum Haupt-Thread, zusammen
  mit den Kanalsignalen, und werden angezeigt, wenn ihr Klang zu hören ist (siehe
  [MOD.md](MOD.md#so-spielt-der-browser-ab)).

---

## Die Anzeige

Der Framebuffer-Renderer (`src/vis.rs`, `src/vis_spec.rs`, mit Hilfsfunktionen in
`src/spectrum.rs`) macht aus jedem Spektrum mehrere Bilder. Die klassische Edition zeichnet
dieselben Daten in JavaScript auf ein Canvas, nach ähnlichen Regeln.

### Dezibel und logarithmische Achse

Das Ohr hört Lautstärke logarithmisch, und Tonhöhe auch: Jede Oktave verdoppelt die Frequenz.
Deshalb zeigt der Rustracker beides logarithmisch.

- **Dezibel:** Für Leistungswerte gilt dB = 10 · log₁₀(Leistung) (`power_db`). Eine Sinusschwingung
  mit voller Lautstärke hat 0 dB, die Hälfte der Amplitude −6 dB. Die Anzeige reicht von 0 bis
  −96 dB, dem Dynamikumfang von 16 Bit. `unit_db` bildet das auf 0 … 1 ab.
- **Frequenzachse:** Sie reicht von 30 Hz bis 20 kHz (oder bis zur halben Abtastrate) und ist
  logarithmisch geteilt (`LogScale`). Jede Oktave ist gleich breit, so wie auf einer Klaviatur.
  Auf einer linearen Achse würde der ganze Bass in den linken Pixeln verschwinden.

### Die Balken

`compute_bands` teilt die Achse in 96 Bänder (die klassische Edition passt die Zahl der Breite
an). Band i reicht von 30 Hz · r^i bis 30 Hz · r^(i+1), mit r = (20000/30)^(1/96). Jedes Band
zeigt den stärksten Bin, den es enthält (`Spectrum::band`). Im Bass sind die Bänder schmaler als
ein Bin; dort wird zwischen den zwei nächsten Bins interpoliert.

Damit die Balken nicht flackern, folgen sie dem Spektrum mit **sofortigem Anstieg und langsamem
Abfall** (`update_disp`): Ein lauterer Wert gilt sofort, danach fällt der Balken um 0,9 der
Skala pro Sekunde. Die **Spitzenmarken** darüber halten den Höchstwert und fallen mit 0,25 pro
Sekunde. So sieht man den Rhythmus und trotzdem, wie laut es kurz vorher war.

### Das Spektrogramm

Unter den Balken läuft das Spektrogramm: ein Bild mit 512 Spalten, in dem jede neue FFT eine
Spalte belegt (`write_spectrogram_column`). Die 200 Zeilen sind wieder logarithmisch auf die
Frequenzen verteilt, hohe Töne oben. Die Farbe zeigt die Lautstärke: Schwarz, dunkles Grün,
Phosphorgrün, Bernstein, Weiß (`wf_color`). Das Bild ist ein Ringpuffer; beim Zeichnen wird es
so verschoben, dass die neueste Spalte rechts steht. So sieht man etwa zwölf Sekunden Musik:
Bassdrums als senkrechte Striche, gehaltene Töne als waagerechte Linien.

### Das 3D-Spektrum

Mit **3D** werden die letzten vier Sekunden zu einer Landschaft. Jede FFT legt eine Zeile der
96 Bandwerte in einen Verlauf mit 220 Plätzen (`push_history`); jede Zeile fällt wie die Balken
langsam ab. Gezeichnet wird von vorn (jetzt) nach hinten (vor vier Sekunden):

- **Perspektive:** Eine Zeile im Abstand z (0 vorn, 1 hinten) wird um den Faktor 1/(1 + z·k)
  kleiner und rückt zum Fluchtpunkt hin.
- **Verdeckte Linien:** Die Zeilen verdecken einander mit einem **schwebenden Horizont**
  (`horizon_line`). Für jede Bildspalte merkt sich das Programm, wie hoch die bisher gezeichneten
  Zeilen schon reichen. Eine weiter hinten liegende Zeile wird nur dort gezeichnet, wo sie über
  diesen Horizont hinausragt, und hebt ihn an. Weil von vorn nach hinten gezeichnet wird,
  verdeckt so jede Zeile die dahinter, ohne dass Flächen gefüllt werden müssen.
- **Alter und Lautstärke:** Ältere Zeilen werden blasser. Laute Zeilen färben sich von Grün nach
  Bernstein. Die vorderste Zeile leuchtet.

### Die stärkste Frequenz

Über den Balken steht zum Beispiel `PEAK 57 HZ = A1  -17.8 DB`: die stärkste Frequenz zwischen
40 Hz und 5 kHz, mit Notenname und Pegel. Drei Dinge machen sie genauer und ruhiger, als es der
stärkste Bin allein wäre (`track_peak`):

- **Zwischen den Bins:** Eine Parabel durch die dB-Werte des stärksten Bins und seiner beiden
  Nachbarn hat ihren Scheitel meist nicht genau auf einem Bin. Ihre Lage gibt die Frequenz
  genauer an als der Bin-Abstand von 10,8 Hz.
- **Ruhe:** Das Spektrum wird für diese Anzeige über eine Viertelsekunde gemittelt, und eine
  andere Note erscheint erst, wenn sie 0,3 Sekunden lang die stärkste war. Sonst wechselt die
  Anzeige mit jedem Block zwischen Bassdrum, Bass und Melodie, über 20-mal pro Sekunde.
- **Hysterese:** Bis 0,8 Halbtöne Abstand zählt ein Ton als dieselbe Note. Bei 55 Hz umfasst
  ein Bin drei Halbtöne, und ein Ton zwischen A1 und A#1 würde sonst hin- und herkippen.

Die Note ergibt sich aus der Frequenz über die MIDI-Nummer: 69 + 12 · log₂(f / 440 Hz),
gerundet; 69 ist das A4 mit 440 Hz.

---

## In der DOS-Edition

Auf dem Pentium 133 kostete eine FFT über 4096 Werte zu viel Zeit. Die DOS-Edition rechnet sie
deshalb nur in den Ansichten, die ein Spektrum zeigen, nur bei jedem zweiten Block, und bei ihren
22 kHz Abtastrate über 2048 Werte. Das umfasst dieselben 93 ms mit demselben Bin-Abstand von
10,8 Hz. Weil der Renderer die Werte einer FFT über 4096 Punkte erwartet, verteilt die
DOS-Schicht die 1025 Werte auf 2049 und interpoliert dazwischen. Die Einzelheiten stehen in
[PENTIUM.md](PENTIUM.md).

## Zum Weiterlesen

- `src/fft.rs`: die FFT, rund 270 Zeilen samt Kommentaren, ohne die Tests.
- `src/spectrum.rs`: Bänder, Spitzen und logarithmische Achse.
- `src/vis_spec.rs`: die Spektrum-Ansichten des Renderers.
- Cooley, J. W.; Tukey, J. W.: *An Algorithm for the Machine Calculation of Complex Fourier
  Series.* Mathematics of Computation 19 (1965), S. 297–301.
