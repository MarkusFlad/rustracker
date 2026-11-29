# Die Ansichten und ihre Effekte

Der Rustracker hat sieben Ansichten. Zwei haben eigene Dokumente: das Spektrum
([FFT.md](FFT.md)) und die beiden Landschaften Voxel und See ([VOXEL.md](VOXEL.md)). Dieses
Dokument beschreibt die übrigen: das Oszilloskop, den Mandelbrot-Zoom, den Würfel und die
Demoszene. Es geht dabei vor allem um das *Wie*: welche Rechnung hinter einem Effekt steckt und
wie er mit der Musik verbunden ist.

Alle Ansichten bekommen dieselben Daten: etwa 43-mal pro Sekunde einen Block mit den Signalen
jedes Kanals, der Summe links und rechts, dem Spektrum und der Position des Replayers
(Song-Position, Zeile, Pattern, Speed, Tempo). Sie zeigen jeden Block erst, wenn sein Klang zu
hören ist (siehe [MOD.md](MOD.md#so-spielt-der-browser-ab)). Aus Zeile und Tempo wissen sie
außerdem, wo im Takt die Musik gerade ist: Ein Schlag sind vier Zeilen, ein Takt sechzehn.

In der Framebuffer-Edition und unter DOS zeichnet Rust alle Ansichten selbst (`src/vis_*.rs`).
Die klassische Edition zeichnet Oszilloskop, Spektrum und Würfel in JavaScript und den
Mandelbrot-Zoom auf der GPU; die Landschaften und die Demoszene übernimmt auch dort Rust.

---

## Das Oszilloskop

Ein Oszilloskop zeigt den Verlauf eines Signals über die Zeit. Die Ansicht (`src/vis_osc.rs`)
hat drei Teile:

- **Master:** die Summe links (grün) und rechts (bernsteinfarben) übereinander.
- **XY:** links als x, rechts als y aufgetragen, eine **Lissajous-Figur**. Ist das Signal mono
  (links = rechts), liegt sie auf der Diagonalen. Je breiter das Stereobild, desto mehr öffnet sie
  sich; gegenphasige Anteile kippen sie zur anderen Diagonalen. So sieht man die Stereo-Verteilung
  auf einen Blick.
- **Kanäle:** eine Spur pro Kanal, mit der Zelle, die der Kanal gerade spielt (`C-3 01 ...`).

Ein Oszilloskop ohne **Trigger** zeigt bei jedem Bild einen zufälligen Ausschnitt; eine
periodische Welle läuft dann wild durchs Bild. Echte Oszilloskope warten deshalb auf einen
bestimmten Moment im Signal. `trigger` macht dasselbe: Es sucht im Block den ersten Nulldurchgang
von unten nach oben und beginnt die Darstellung dort. Ein gehaltener Ton steht so still im Bild,
und man sieht seine Wellenform: Sinus, Rechteck, Sägezahn.

Die Linien leuchten wie auf einer Bildröhre: Um jede Linie werden einige leicht versetzte,
fast durchsichtige Kopien gezeichnet und darüber die Linie selbst in voller Helligkeit
(`trace_line`). Die klassische Edition ahmt außerdem das Nachleuchten
des Phosphors nach. Sie löscht das Bild nicht, sondern legt nur eine halbdurchsichtige dunkle
Fläche darüber, sodass ältere Spuren langsam verblassen. Unter DOS zeichnet das Oszilloskop
höchstens einen Punkt pro Bildspalte, weil der Pentium 133 sonst zu viele Linien zeichnen müsste.

---

## Der Mandelbrot-Zoom

### Das Fraktal

Die Mandelbrot-Menge besteht aus allen komplexen Zahlen c, für die die Folge

$$z_0 = 0, \qquad z_{n+1} = z_n^2 + c$$

beschränkt bleibt. Für jeden Bildpunkt (ein c) rechnet das Programm die Folge, bis |z| > 2 wird
(dann läuft sie sicher ins Unendliche) oder eine Höchstzahl von Iterationen erreicht ist (dann
gilt der Punkt als Teil der Menge und wird schwarz). Die Zahl der Iterationen bis zum Entkommen
bestimmt die Farbe.

Mit ganzen Iterationszahlen sähe man harte Farbstufen. Deshalb rechnet `escape_index` einen
**weichen** Wert aus, mit dem gängigen Ausdruck

$$\nu = n + 1 - \log_2 \log_2 |z_n|$$

Er wächst stetig, auch zwischen zwei Iterationen, und wird in 16 Stufen pro Iteration
gespeichert. Daraus wird ein Index in eine Palette mit 2048 Farben, die aus sechs Farbstützpunkten
mit weichen Übergängen entsteht (`make_palette`). Drei Paletten gibt es, umschaltbar mit
**Colours** (Taste P).

Je tiefer man hineinzoomt, desto mehr Iterationen braucht der Rand der Menge, um sauber
auszusehen. `max_iter` steigt deshalb mit der Zoomtiefe, von 64 bis 3000.

### Der Regisseur

Ein Zoom allein wäre schön, aber nicht musikalisch. Der „Regisseur“ (`direct` in
`src/vis_mandel.rs`) bindet jede Bewegung an die Musik, und zwar über die Position des Replayers,
nicht über die Lautstärke. Dadurch landen die Bewegungen genau auf dem Schlag:

- **Eine Reise pro Song-Position.** Jede neue Position der Order-Liste beginnt eine neue Fahrt zu
  einem anderen berühmten Ort der Menge: Seahorse Valley, Double Spiral, Elephant Valley, eine
  Spirale und ein Mini-Mandelbrot. Am Anfang blitzt das Bild auf.
- **Ein Zoomschub pro Schlag.** Die Zoomtiefe wächst mit jedem Schlag um einen Schritt, mit einer
  Kurve, die schnell anfängt und weich landet. Wie groß der Schritt ist, hängt von der
  Lautstärke ab: In lauten Passagen geht es schneller hinein. Jeder Ort hat eine größte Tiefe, die
  seine Koordinaten noch sauber hergeben.
- **Kreisen und Schwingen.** Der Bildmittelpunkt wandert pro Schlag eine Vierteldrehung auf einem
  kleinen Kreis um den Zielpunkt, und pro Takt schwingt das Bild leicht nach links oder rechts.
- **Farben im Takt.** Jede gespielte Note verschiebt die Palette ein Stück weiter, je mehr Kanäle
  gleichzeitig spielen, desto mehr. Auf der Eins jedes Takts blitzt es.

### Schnell genug rechnen

Ein Mandelbrot-Bild in voller Auflösung kostet Millionen Iterationen, und der Zoom soll flüssig
laufen. Dafür gibt es mehrere Wege:

- **GPU** (klassische Edition, `www/mandel.js`): Ein WebGL2-Shader rechnet jeden Pixel parallel
  auf der Grafikkarte. Grafikkarten rechnen schnell nur in einfacher Genauigkeit (fp32, etwa
  sieben Dezimalstellen). Ab einer gewissen Zoomtiefe reicht das nicht mehr; dann schaltet der
  Shader auf **df64**: Jede Zahl wird als Summe zweier fp32-Werte dargestellt (Wert und Fehler),
  das ergibt fast doppelte Genauigkeit für einen Bruchteil der Geschwindigkeit.
- **Rust/WASM-SIMD** (`kernel/mandel_wasm.rs`): Ein Kern in Rust für WebAssembly mit
  SIMD-Befehlen rechnet zwei Pixel pro Befehl (zwei `f64` in einem 128-Bit-Register) und hält vier
  solche Paare gleichzeitig in Arbeit. So muss der Prozessor nicht auf das Ergebnis jeder
  Multiplikation warten, bevor er die nächste beginnt. Mehrere Web Worker rechnen je einen Streifen
  des Bildes. Für die Framebuffer-Edition liefert der Kern statt Farben die Palettenindizes, damit
  Rust die Farben im Takt verschieben kann.
- **Ohne SIMD** und unter DOS rechnet der Renderer selbst (`mb_work`), mit einem festen Anteil
  Arbeit pro Bild, über mehrere Bilder verteilt.

Weil ein neues Bild länger dauern kann als ein Bildwechsel, zeigt die Ansicht immer das letzte
fertige Bild, aber **umprojiziert** auf den aktuellen Ausschnitt (`mb_blit`): gedreht, gezoomt und
bilinear abgetastet. Das Bild ist rundherum etwas größer berechnet (Faktor 1,3), damit beim Drehen
keine Ecken fehlen. So bleibt die Bewegung flüssig, auch wenn nur alle paar Bilder ein neues
Fraktal fertig wird. Weil die Position im Puffer von Pixel zu Pixel um denselben Betrag
weiterrückt, läuft sie in 16.16-Festkomma: Der ganzzahlige Teil wählt die vier Nachbarn, die
nächsten 8 Bit sind die Gewichte, und die vier Farben werden in einem Schritt gemischt
(`bilinear` in `src/gfx.rs`, Rot und Blau gemeinsam in einer Multiplikation). Außerdem passt der Renderer die **Auflösung** an (`mb_finish`): Braucht ein
Bild mehr als etwa acht Bildwechsel, rechnet er das nächste gröber; geht es in drei, wieder
feiner. Oben rechts steht die aktuelle Stufe (`1/3.8` heißt: ein Rechenpunkt auf 3,8 × 3,8 Pixel).

---

## Der Würfel

Der Würfel zeigt sechs Ansichten gleichzeitig auf seinen Seiten: Oszilloskop, XY-Figur,
Spektrum 2D, Spektrum 3D, die laufenden Noten und den Mandelbrot-Zoom. Er taumelt langsam um zwei
Achsen, sodass jede Seite irgendwann nach vorn kommt, und pulsiert auf jedem Schlag.

**In der klassischen Edition** ist er ein CSS-3D-Würfel: sechs Canvas-Elemente, jedes mit einer
eigenen Drehung an seinen Platz gesetzt, und ein Elternelement mit `transform-style: preserve-3d`,
das sich dreht. Den Rest erledigt der Browser auf der GPU.

**In der Framebuffer-Edition und unter DOS** gibt es keine GPU, also macht Rust alles selbst
(`src/vis_cube.rs`), ein kleiner 3D-Renderer:

1. **Texturen:** Jede Seite wird in ein eigenes Bild mit 256 × 256 Pixeln gezeichnet (128 × 128
   unter DOS), mit demselben Code wie die großen Ansichten.
2. **Drehen und projizieren:** Die acht Ecken werden erst um die x-, dann um die y-Achse gedreht
   und perspektivisch auf den Bildschirm projiziert (`Projected::new`).
3. **Unsichtbare Seiten weglassen:** Liegen die Ecken einer Seite auf dem Bildschirm im
   umgekehrten Drehsinn (das Vorzeichen eines Kreuzprodukts verrät es), zeigt sie von der Kamera
   weg (`visible`). Bei einem Würfel reicht das, damit
   sich nichts falsch überdeckt.
4. **Licht:** Jede sichtbare Seite wird nach dem Winkel zwischen ihrer Normalen und einer festen
   Lichtrichtung heller oder dunkler (`shade`). Dafür wird die Normale einmal pro Seite und Bild
   auf die Länge 1 gebracht, mit einer Quadratwurzel. Der berühmte Trick aus Quake III für den
   schnellen Kehrwert der Wurzel würde hier nichts bringen: Es sind höchstens drei Wurzeln pro
   Bild.
5. **Texturieren, wie Quake 1 seine Wände zeichnet** (`fill_face`): Jede Seite wird Zeile für
   Zeile gefüllt, mit genau den Pixeln, deren Mitte in ihr liegt. Welcher Punkt der Textur in
   einen Pixel gehört, muss **perspektivisch korrekt** sein: Interpoliert man die
   Texturkoordinaten einfach linear, verbiegen sich gerade Linien, sobald die Seite schräg steht
   (so sahen die Texturen der PlayStation 1 aus). Linear auf dem Bildschirm sind u/z, v/z und
   1/z; erst die Division ergibt u und v. Pro Pixel zu teilen ist exakt, aber teuer: Eine
   Division kostet auf dem Pentium 39 Takte. Quake 1 teilte deshalb nur alle 16 Pixel und
   interpolierte dazwischen linear. Der Fehler dabei ist winzig, weil sich 1/z auf 16 Pixeln
   kaum ändert. Genauso macht es `fill_span`: u und v laufen zwischen den exakten Punkten in
   16.16-Festkomma, und die innere Schleife besteht nur aus ganzen Zahlen. Die Division für die
   nächsten 16 Pixel beginnt, *bevor* die Schleife die aktuellen zeichnet. Auf dem Pentium
   rechnet die FPU sie dann nebenher, während die Ganzzahl-Einheiten zeichnen. Steht eine Seite
   fast parallel zur Blickrichtung, ändert sich 1/z schnell; dann wählt `span_shift` kürzere
   Abschnitte (8, 4, 2 oder 1 Pixel), sodass die Textur höchstens etwa einen halben Pixel
   danebenliegt. Die Helligkeit kommt aus drei Tabellen mit 256 Einträgen statt aus
   Multiplikationen. Ein Test vergleicht das Ergebnis mit dem früheren, exakten Verfahren (zwei
   Dreiecke, eine Division pro Pixel): Bei 90 Stellungen und 4,3 Millionen Pixeln deckt die neue
   Füllung genau dieselben Pixel ab, und nur 85 zeigen einen Texel, der mehr als einen Pixel
   danebenliegt.
6. **Kanten:** Die Kanten leuchten leicht, damit der Würfel vor dem dunklen Hintergrund steht.

---

## Die Demoszene

In den 80ern und 90ern programmierten junge Leute auf C64, Amiga und PC „Demos“: Programme, die
nur zeigen, was die Hardware kann, mit Grafik und Musik, oft gemacht für Wettbewerbe auf
Partys. Der Tracker und das MOD-Format stammen aus dieser Szene. Die Ansicht
(`src/vis_demo.rs`) verbeugt sich vor ihr mit vier klassischen Effekten. Jede Song-Position
wechselt zum nächsten; unten links steht, welcher es ist.

### Amiga: Copper-Bars

Der Amiga hatte einen Koprozessor, den **Copper**, der im Takt des Bildaufbaus Register der
Grafikhardware umschreiben konnte, zum Beispiel eine Farbe von Zeile zu Zeile. So entstanden ohne
jede Arbeit des Hauptprozessors waagerechte Farbbalken mit Verläufen, die „Copper-Bars“, die auf
und ab schwingen.

Hier gibt es einen Balken pro Kanal, jeder mit einem Verlauf dunkel – Farbe – weiß – Farbe –
dunkel. Die Balken schwingen auf Sinusbahnen und gleichzeitig in die Tiefe (`bar_depth`). Sie
werden von hinten nach vorn gezeichnet, damit die vorderen die hinteren verdecken. Spielt ein
Kanal eine Note, blitzt sein Balken weiß auf. Dahinter fliegt ein **Sternenfeld** auf die Kamera
zu: 220 Sterne mit zufälliger Richtung, deren Bildposition x/z und y/z ist; je näher, desto
heller und größer, und je lauter die Musik, desto schneller.

### PC: Plasma

Ein Plasma ist eine Fläche aus fließenden Farben. Für jeden Pixel werden vier Sinuswellen
addiert: eine über x, eine über y, eine über x + y und eine über ein „verbogenes“ y, jede mit
eigener Geschwindigkeit in der Zeit (`draw_plasma`). Die Summe ist ein Index in eine Palette mit
256 Farben, deren Rot, Grün und Blau selbst gegeneinander verschobene Sinuskurven sind, also ein
Regenbogen ohne harte Kanten. Die ganze Palette rotiert mit der Zeit und auf dem Schlag.

Das Drehen der Palette war auf VGA-Karten der eigentliche Trick: Man musste nicht ein einziges
Pixel neu zeichnen, nur 256 Farben in der Karte ändern, und das ganze Bild floss. Auch die Sinus
kamen aus einer Tabelle (`dm_sin`, 256 Einträge), weil Gleitkomma auf dem 386 viel zu langsam war.
Der Rustracker macht es genauso: Die innere Schleife besteht nur aus Tabellenzugriffen und
Additionen ganzer Zahlen. Deshalb läuft das Plasma auch unter DOS flott.

### PC: Rotozoomer

Ein Rotozoomer dreht und skaliert eine Textur über den ganzen Bildschirm. Die Textur ist ein
256 × 256 großes **XOR-Muster**: Der Farbwert an (x, y) ist x XOR y, ein typisches, sofort
erkennbares Demo-Muster, hier zusätzlich in einem Schachbrett aus 32er-Feldern abgedunkelt.

Für jeden Pixel des Bildschirms braucht man den zugehörigen Punkt der Textur. Die Rechnung mit
Sinus und Kosinus pro Pixel wäre teuer. Aber eine Drehung mit Skalierung ist linear: Ein Schritt
nach rechts im Bild ist immer derselbe Schritt (du, dv) in der Textur, ein Schritt nach unten
immer (−dv, du). `draw_rotozoomer` rechnet deshalb nur einmal pro Bild Winkel und Zoom aus und
kommt danach mit **zwei Additionen pro Pixel** aus, in 16.16-Festkomma (16 Bit vor, 16 Bit nach
dem Komma). Die Textur wiederholt sich, weil nur die unteren 8 Bit der Koordinaten zählen. Der
Zoom schwingt langsam und pulsiert auf jedem Schlag.

### C64: Rasterzeilen

Der Videochip des C64, der VIC-II, konnte einen Interrupt auslösen, wenn der Bildaufbau eine
bestimmte Zeile erreichte. Wer in diesem Moment die Rahmenfarbe änderte, bekam waagerechte
Streifen im Rahmen, die **Rasterbalken**, weit über die 16 Farben hinaus, die ein Bild sonst
gleichzeitig zeigen konnte.

Die Ansicht zeigt den bekannten blauen Startbildschirm mit `READY.` und blinkendem Cursor. Durch
den Rahmen laufen Rasterbalken in den 16 Farben des C64 (nach den gängigen Messungen des
VIC-II-Signals), einer pro Kanal, die mit den Noten aufleuchten.

### Über allem: Logo und Sinus-Scroller

- **Logo:** „RUSTRACKER“ steht oben, in Zeilen aus wechselnden Copper-Farben, und hüpft auf jedem
  Schlag.
- **Sinus-Scroller:** Unten läuft ein Text durchs Bild, die vielleicht bekannteste Zutat jeder
  Demo. Jede Punktspalte der Buchstaben hat ihre eigene Höhe auf einer laufenden Sinuswelle
  (`draw_scroller`), sodass der Text wie eine Schlange wogt. Die Zeilen der Schrift haben einen
  Farbverlauf von Hellgelb nach Dunkelrot, darunter liegt ein Schatten. Die Schrift ist der
  eigene 5×7-Pixel-Font des Renderers (`src/font.rs`), Punkt für Punkt vergrößert.
- **Der Text:** der Songtitel, dann die Namen aller Samples, dann Grüße an die Szene. Die
  Sample-Namen sind kein Zufall: In MOD-Dateien haben Musiker dort traditionell ihre Grüße,
  Kontaktadressen und Kommentare versteckt, weil sonst kein Platz für Text war. Der Scroller liest
  sie damit endlich einmal laut vor.

---

## Zum Weiterlesen

- `src/vis_osc.rs`, `src/vis_mandel.rs`, `src/vis_cube.rs`, `src/vis_demo.rs`: die Ansichten.
- `kernel/mandel_wasm.rs` und `www/mandel.js`: SIMD-Kern und GPU-Engine des Zooms.
- [FFT.md](FFT.md): Spektrum und Spektrogramm. [VOXEL.md](VOXEL.md): die Landschaften.
- [MOD.md](MOD.md): woher die Daten kommen, die alle Ansichten zeigen.
