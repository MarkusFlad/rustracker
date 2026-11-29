# Voxel Space: die Mandelbrot-Landschaft und der See

Zwei Ansichten des Rustrackers sind Landschaften, über die eine Kamera fliegt: die
**Voxel-Landschaft**, die aus dem Mandelbrot-Zoom ein Gebirge macht, und der **See**, dessen
Wasser der Bass in Wellen versetzt. Beide zeichnet derselbe kleine Renderer
(`src/voxel_space.rs`) mit einem Verfahren, das 1992 mit dem Hubschrauberspiel
*Comanche: Maximum Overkill* von NovaLogic berühmt wurde. Dieses Dokument erklärt das
Verfahren, wie aus einem Fraktal eine Höhenkarte wird und wie die Wellen im See entstehen.

---

## Die Idee von Voxel Space

Eine 3D-Landschaft besteht hier nicht aus Dreiecken, sondern aus zwei Bildern: einer
**Höhenkarte** (für jeden Punkt des Bodens eine Höhe) und einer **Farbkarte** (für jeden Punkt
eine Farbe). Jeder Punkt ist eine Säule bis zu seiner Höhe, ein „Voxel“ im weiteren Sinn. Um ein
Bild zu zeichnen, braucht man nur eines:

> Für jede Bildspalte läuft ein Strahl von der Kamera aus über die Karte, von vorn nach hinten.
> An jedem Schritt liest er Höhe und Farbe und rechnet aus, bis zu welcher Bildzeile der Boden
> dort reicht. Ragt er höher hinauf als alles, was in dieser Spalte schon gezeichnet ist, wird
> das Stück dazwischen in seiner Farbe gefüllt.

Weil von vorn nach hinten gezeichnet wird, genügt pro Spalte eine einzige Zahl, um Verdeckung
zu lösen: die bisher erreichte Höhe im Bild, der **Y-Puffer**. Ein Berg weiter hinten erscheint
nur, wo er über den vorderen hinausragt. Kein Pixel wird zweimal gezeichnet, und sobald die
Spalte bis oben gefüllt ist, kann der Strahl aufhören. Das machte das Verfahren auf den 386ern
und 486ern der frühen 90er schnell genug für bewegte Landschaften, als Polygon-Grafik das noch
lange nicht war.

### Ein Strahl im Detail

Die Kamera hat eine Position (x, y), eine Höhe z und eine Blickrichtung (vorwärts und rechts als
Vektoren). Für Bildspalte `col` zeigt der Strahl nach vorn plus ein Stück nach rechts oder
links, je weiter die Spalte von der Bildmitte entfernt ist. Bei Entfernung `d` steht er über dem
Kartenpunkt (x + dx · d, y + dy · d). Ein Boden der Höhe h erscheint dort in der Bildzeile

```
Bildzeile = Horizont + (Kamerahöhe − h) · Brennweite / d
```

Das ist die übliche Zentralprojektion: Je weiter weg, desto näher am Horizont. So sieht die
Schleife in `column` aus (gekürzt):

```rust
let mut ybuf = s.h;                    // Y-Puffer: bisher erreichte Bildzeile (unten = Bildhöhe)
let mut z = 0.06;                      // Entfernung
while z < ZMAX && ybuf > 0 {
    let idx = map.index(cam.x + dx * z, cam.y + dy * z);
    if idx >= 0 {
        let hh = höhe(idx);
        let sy = (cam.horizon + (cam.z - hh) * cam.focal / z) as i32;
        if sy < ybuf {                 // ragt über das bisher Gezeichnete hinaus
            fill_span(s, col, max(sy, 0), ybuf, shade(farbe(idx), z, flash));
            ybuf = sy;
        }
    }
    z += z * 0.011 + 0.0015;           // nach hinten immer größere Schritte
}
```

Drei Dinge fallen auf:

- **Wachsende Schritte.** In der Nähe ist jeder Kartenpunkt groß im Bild, in der Ferne winzig.
  Deshalb wächst der Schritt mit der Entfernung (um 1,1 % pro Schritt). Hinten liest der Strahl
  nur noch jeden zweiten oder dritten Punkt, ohne dass man es sieht. Das ist eine einfache Form
  von „Level of Detail“.
- **Nur waagerecht drehen.** Die Kamera kann sich drehen, aber nicht neigen. Nach oben oder unten
  schaut sie, indem der Horizont im Bild verschoben wird. Bei kleinen Winkeln fällt das nicht
  auf, und die Rechnung bleibt eine Division pro Schritt.
- **Dunst.** Weit entfernte Punkte verblassen in die Farbe des Himmels: Der Anteil des Dunsts
  wächst mit dem Quadrat der Entfernung (`shade`). Das versteckt die Grenze der Sichtweite und
  gibt Tiefe. Ein Lichtblitz auf betonten Takten hellt alles auf.

### Grob und fein

So, wie oben beschrieben, nimmt der Strahl immer den Kartenpunkt, über dem er gerade steht. Aus
der Nähe sieht man deshalb Blöcke, die kantigen „Voxel“. Der Knopf **Coarse/Fine** (Taste R)
schaltet um:

- **Grob** (`column`): nächster Kartenpunkt, Schritte wie oben. Das ist der Look der 90er und
  unter DOS die Voreinstellung.
- **Fein** (`column_fine`): Höhe und Farbe werden zwischen den vier umliegenden Kartenpunkten
  bilinear interpoliert, und die Schritte sind etwa halb so groß. Aus den Blöcken wird eine glatte
  Fläche, für etwa doppelte Rechenzeit.

Für den See gibt es im feinen Modus noch eine Verfeinerung, siehe unten.

---

## Die Mandelbrot-Landschaft

Die Voxel-Landschaft (`src/vis_voxel.rs`) nimmt das Bild, das der Mandelbrot-Zoom gerade
berechnet hat (wie es entsteht, steht in [EFFEKTE.md](EFFEKTE.md#der-mandelbrot-zoom)), und macht
daraus eine Höhenkarte.

### Von Iterationen zu Höhen

Für jeden Bildpunkt kennt der Zoom die Zahl der Iterationen, nach der die Folge
z → z² + c die Grenze überschritten hat, in 16 Schritten pro Iteration für weiche Übergänge.
Punkte, die nie entkommen, gehören zur Mandelbrot-Menge. Die naheliegende Abbildung „mehr
Iterationen = höher“ gibt eine schlechte Landschaft: Fast alle Punkte entkommen nach wenigen
Iterationen, nur ein schmaler Saum am Rand der Menge braucht viele. Man bekäme eine flache Ebene
mit dünnen Nadeln.

Deshalb verteilt `build_heights` die Höhen mit einem **Histogrammausgleich**: Die Höhe eines
Punktes ist der Anteil der Punkte außerhalb der Menge, die *mehr* Iterationen brauchen als er.

- Die Punkte, die am schnellsten entkommen, weit weg von der Menge, werden die Gipfel (Höhe 1).
- Der Rand der Menge, wo es viele Iterationen braucht, liegt in den Tälern.
- Die Menge selbst liegt auf Höhe 0, schwarz, wie ein See aus Tinte.
- Jede Höhenstufe kommt im Bild etwa gleich oft vor, die Landschaft ist also gleichmäßig
  gegliedert.

Dafür zählt `build_histogram` einmal pro neuem Bild, wie viele Punkte jede Iterationszahl haben,
und summiert auf. Die Höhe eines Punktes ist dann eins minus (Zahl der Punkte mit weniger
Iterationen / Zahl aller Punkte außerhalb), mit dem Bruchteil innerhalb seiner Iterationsstufe.

### Licht und Farbe

- **Licht:** `build_light` schätzt die Neigung jedes Punktes aus den Höhen seiner Nachbarn
  links, rechts, oben und unten. Hänge, die zum Licht oben links zeigen, werden hell, abgewandte
  dunkel (zwischen etwa einem Viertel und voller Helligkeit). Ohne dieses Licht sähe man die
  Form der Berge kaum.
- **Farbe:** Jeder Punkt behält die Farbe aus dem 2D-Bild des Zooms (`build_colours`),
  einschließlich der Farbverschiebung bei jeder gespielten Note. Die Landschaft wechselt also im
  Takt ihre Farben, ohne dass die Höhen neu berechnet werden müssen.

### Die Kamera

Die Landschaft liegt so in der Welt, dass ±1 dem aktuellen Ausschnitt des Zooms entspricht
(`voxel_map`). Weil der Zoom stetig tiefer geht, wachsen die Berge langsam heran, auch zwischen
zwei fertigen Bildern. Die Kamera umkreist die Mitte einmal pro Minute, kommt ein wenig näher und
entfernt sich wieder und schaut an der Mitte vorbei, sodass sie um die Gipfel herumfliegt
(`Orbit`, gemeinsam mit dem See). Auf jedem Schlag sackt sie kurz ein wenig ab.

---

## Der See

Der See (`src/vis_lake.rs`) ist eine Wasserfläche aus 240 × 240 Gitterzellen mit einer Insel,
umgeben von Hügeln. Die Musik wirft Steine hinein, und die Wellen breiten sich aus, überlagern
sich und werden am Ufer zurückgeworfen.

### Die Wellengleichung

Die Wasseroberfläche ist eine Höhe u für jede Zelle. Wie echte Wellen folgt sie der
**Wellengleichung**: Die Beschleunigung einer Stelle ist proportional dazu, wie stark sie von
ihren Nachbarn abweicht. Diskret, mit dem Laplace-Operator aus den vier Nachbarn, wird daraus ein
einfacher Schritt (`wave_step`):

```
Laplace  = u[links] + u[rechts] + u[oben] + u[unten] − 4 · u
u_neu    = (2 · u − u_alt + c² · Laplace) · Dämpfung
```

Das sind die drei Zutaten:

- **2u − u_alt** ist die Trägheit: Eine Stelle, die sich gerade hebt, hebt sich weiter. Deshalb
  hält das Programm zwei Puffer, den aktuellen und den vorigen Schritt, und schreibt das Ergebnis
  über den älteren (danach tauschen sie die Rollen).
- **c² · Laplace** ist die Rückstellkraft: Eine Stelle, die höher ist als ihre Nachbarn, wird nach
  unten gezogen. c² = 0,3 bestimmt die Geschwindigkeit der Wellen. Über 0,5 würde das Verfahren
  instabil und explodieren; das ist die Stabilitätsgrenze dieses Schemas in zwei Dimensionen.
- **Dämpfung** 0,994 pro Schritt lässt die Wellen langsam abklingen.

Zellen außerhalb des Sees bleiben immer bei null. Für die Wellen ist das eine feste Wand: Sie
werden am Ufer und an der Insel zurückgeworfen. Weil die Gleichung linear ist, addieren sich
Wellen einfach; zwei Wellenberge, die sich treffen, ergeben einen höheren, ein Berg und ein Tal
heben sich auf. Das sieht man, wenn mehrere Ringe gleichzeitig unterwegs sind.

Die Simulation rechnet in festen Schritten von 1/120 Sekunde, unabhängig von der Bildrate
(höchstens acht Schritte pro Bild, damit ein langsamer Rechner nicht hinterherhinkt). So laufen
die Wellen auf jedem Rechner gleich schnell.

### Die Steine

Ein Stein ist eine Delle in Form einer Glockenkurve (`drop_stone`), aus der sich ein Ring
ausbreitet. Wann einer fällt, entscheidet die Musik (`listen`):

- **Bass:** Der Pegel des tiefsten Basses ist der Mittelwert der untersten 10 der 96
  Spektrum-Bänder, etwa 30 bis 75 Hz. Springt er deutlich über seinen gleitenden Mittelwert, ist
  das ein Einsatz, typisch eine Bassdrum. Dann fällt ein Stein, umso größer, je stärker der
  Sprung.
- **Takt:** Auf jedem Schlag (alle vier Zeilen) ohne Basseinsatz fällt ein kleinerer Stein.
- Der Ort, an dem die Steine fallen, kreist langsam um die Mitte des Sees. So entstehen keine
  ewig gleichen Ringe, sondern Muster, die sich überlagern.

Oben rechts zeigt die Ansicht den Basspegel und die Zahl der Steine: `LAKE BASS 63% WAVES 40`.

### Ufer, Insel und Farben

Das Ufer ist ein Kreis, verformt durch einige Oberschwingungen
(r(θ) = R · (1 + Σ aᵢ · sin(nᵢθ + pᵢ)) mit n = 2, 3, 5, 9). Das ergibt eine natürlich wirkende
Bucht-und-Landzungen-Form; die Insel ist ein kleinerer Kreis mit eigenen Oberschwingungen. Für
jede Zelle berechnet `build_shore` einmal den vorzeichenbehafteten Abstand zum Ufer (negativ im
Wasser) und daraus die Höhe des Landes: Es steigt vom Wasser weg an, mit sanften Hügeln.

Die Farben: Sand am Wasser, darüber Gras, das nach oben in Fels übergeht, alles mit Licht nach
der Neigung wie bei der Mandelbrot-Landschaft. Das Wasser ist in der Ruhe dunkles Türkis, wird auf
Wellenbergen heller und bekommt auf hohen Bergen weiße Schaumkronen (`water_colour`). Auch hier
gibt die Neigung Licht und Schatten, sodass man die Wellen als Relief sieht.

Das Ufer zu berechnen ist teuer. Auf dem Pentium 133 dauerte es anfangs so lange, dass das
Programm eingefroren wirkte (siehe [PENTIUM.md](PENTIUM.md)). Heute geschieht es einmal beim
ersten Aufruf des Sees, mit vorberechneten Winkelfunktionen.

### Das glatte Ufer im feinen Modus

Im groben Modus ist jede Zelle entweder Wasser oder Land, und das Ufer folgt den Zellen als
Treppe. Im feinen Modus gibt die Karte dem Renderer mehr mit (`Shore`): den Abstand zum Ufer für
jede Zelle, eine Höhen- und Farbschicht für das Wasser, eine für das Land (das unter dem Wasser
weiterläuft) und eine für den Sand. `column_fine` interpoliert für jeden Punkt den Abstand zum
Ufer und entscheidet *pro Pixel*, ob Wasser, Strand oder Land zu sehen ist, mit weichen
Übergängen. So wird das Ufer eine glatte Kurve statt einer Treppe aus Gitterzellen.

### Die Kamera

Die Kamera umkreist den See einmal in etwa einer Minute, entfernt sich in anderthalb Minuten
einmal und kommt zurück und steigt und sinkt in etwa einer Minute. Sie zielt dabei immer auf den
See: Der Horizont wird so gesetzt, dass die Mitte des Sees auf einer festen Höhe im Bild bleibt.

---

## Zum Weiterlesen

- `src/voxel_space.rs`: der Renderer, wiederverwendbar für jede Höhenkarte mit Farben.
- `src/vis_voxel.rs`: die Mandelbrot-Landschaft.
- `src/vis_lake.rs`: der See mit Wellengleichung, Ufer und Steinen.
- Eine sehr anschauliche Erklärung des Comanche-Verfahrens mit Beispielcode hat Sebastian Macke
  geschrieben (Projekt „VoxelSpace“ auf GitHub).
