import os,html
S='/tmp/claude-0/s/538097521529/scratchpad/pdf'; R='/home/user/spoerkfabian-oss'
G='https://github.com/spoerkfabian-oss/'
from PIL import Image
def crop(src,dst,box=None):
    im=Image.open(src).convert('RGB'); im=im.crop(box) if box else im; im.save(f'{S}/{dst}'); return dst
ui='/tmp/claude-0/s/538097521529/scratchpad/ui/'
crop(ui+'pdf_song4.png','m1.png',(0,0,1600,874))
apps=[
 dict(n='Musiton',k='Musikstudio',c='#1f7ea3',icon='/home/user/Musiton/crates/musiton-app/assets/icon-256.png',img=['m1.png'],repo='Musiton',
  one='Ein komplettes Musikprogramm: Songs aufnehmen, komponieren, mischen und als Datei ausgeben.',
  what=['Spuren für Aufnahmen, Instrumente und Gruppen, so viele du brauchst','Eigene Instrumente von Synthesizer und Bass bis Klavier, Streicher und Schlagzeug, alle mit fertigen Klängen','Effekte wie Hall, Echo, Kompressor und EQ, dazu Effekte, die Noten verändern, zum Beispiel ein Arpeggiator','Noten malen, Linien ziehen, Akkorde stempeln und Melodien erzeugen lassen','Fertige Vorlagen für viele Musikrichtungen','Weitere kostenlose Instrumente und Effekte mit einem Klick laden'],
  who='Alle, die am Computer Musik machen wollen, vom ersten Beat bis zum fertigen Song.',
  state='Veröffentlicht. Bekommt laufend neue Funktionen und aktualisiert sich selbst.'),
 dict(n='Soundify',k='Synthesizer',c='#7a5bd0',icon=R+'/soundify/crates/soundify-app/assets/icon-256.png',img=['soundify.png'],repo='Soundify',
  one='Ein Wavetable-Synthesizer: Er baut Klänge aus Wellenformen, die sich beim Spielen verwandeln.',
  what=['Zwei Klangquellen mit bis zu 16 Stimmen gleichzeitig pro Ton, dazu Bass-Welle und Rauschen','Die Wellenform ist als 3D-Bild zu sehen und bewegt sich mit den Reglern','Eigene Wellenformen malen oder aus Audiodateien laden','Spielbar mit Maus, Computertastatur oder MIDI-Keyboard','Läuft allein oder als Plugin (VST3 und CLAP) in Musiton und anderen Musikprogrammen'],
  who='Musikerinnen und Musiker, die eigene Klänge bauen möchten.',
  state='Veröffentlicht, im Ausbau. Als Nächstes kommen Filter, bewegte Regler, Effekte und fertige Klänge.'),
 dict(n='Ambiton',k='Geräusche',c='#c47a22',icon=R+'/ambiton/crates/ambiton-app/assets/icon-256.png',img=['ambiton.png'],repo='Ambiton',
  one='Erzeugt Geräusche für Spiele und Filme, ganz ohne Aufnahmen: Alles wird berechnet.',
  what=['Schritte, Holz, Metall, Stein und Glas','Wind, Regen, Feuer und Höhlen, dazu Motoren vom Auto bis zum Lkw','Zischen, Bedienklänge und Laser','„Randomize“ würfelt immer neue Varianten derselben Art','Bis zu 500 Varianten auf einmal als WAV-Dateien ausgeben','Alle erzeugten Geräusche darf man frei verwenden, auch in verkauften Projekten'],
  who='Alle, die Spiele, Videos oder Hörspiele machen und schnell passende Geräusche brauchen.',
  state='Veröffentlicht. Eine Version mit besseren Klängen ist in Arbeit.'),
 dict(n='Ungine',k='Spiele-Engine',c='#3f8f5d',icon=R+'/ungine/resources/ungine.png',img=['ungine.png'],repo='Ungine',
  one='Eine Werkstatt für 3D-Spiele: Welt bauen, Regeln festlegen, spielen und als fertiges Spiel verpacken.',
  what=['Editor, in dem man Objekte, Licht, Gelände und Kameras platziert und sofort ausprobiert','Spielregeln ohne Programmieren: Bausteine verbinden statt Code schreiben','Physik, Animationen, Partikel, 3D-Ton und Figuren, die ihren Weg selbst finden','Eigene Materialien und Oberflächen im Baukasten zusammenstellen','Fertige Spiele für Windows und Linux verpacken'],
  who='Alle, die eigene 3D-Spiele entwickeln wollen.',
  state='Veröffentlicht. Braucht eine Grafikkarte mit Vulkan 1.3. Als Nächstes kommt ein Generator für Landschaften.'),
 dict(n='Timesaver',k='Messgerät für Programme',c='#b04a55',icon=R+'/timesaver/crates/trace-app/assets/icon.png',img=['timesaver.png'],repo='Timesaver',
  one='Zeigt, womit ein Programm seine Zeit verbringt, und findet die Stellen, an denen es ruckelt.',
  what=['Zeitleiste mit allem, was gleichzeitig im Programm passiert','Ruckler sind rot markiert und mit einem Klick zu finden','Liste der zehn größten Zeitfresser','Zwei Momente direkt vergleichen','Laufende Programme live beobachten'],
  who='Entwicklerinnen und Entwickler von Spielen, Musikprogrammen und anderen schnellen Anwendungen.',
  state='Veröffentlicht. Misst Programme in Rust und C++, darunter Musiton, Soundify und Ungine.'),
 dict(n='SysMon',k='Systemmonitor',c='#3a78c2',icon=None,img=['sysmon_disk.png','sysmon_hardware.png'],repo='SysMon',
  one='Zeigt, was die Festplatte füllt und wie es dem Computer gerade geht.',
  what=['Speicherplatz als Karte: je größer eine Datei, desto größer ihr Rechteck','Nach Videos, Bildern oder Zwischenspeichern filtern','Auslastung, Temperatur, Lüfter, Grafikkarte und Akku live mit Verlauf','Löscht nie von selbst: Dateien kommen nur nach Rückfrage in den Papierkorb'],
  who='Alle mit einem Linux-Computer, die Platz schaffen oder Probleme finden wollen.',
  state='Funktioniert, aber noch nicht als Paket zum Herunterladen. Nur für Linux.'),
 dict(n='Knowlify',k='Notizbuch',c='#8a7a2c',icon=None,img=['knowlify.png'],repo='Knowlify',
  one='Ein schnelles Notizbuch für Wissen und Projekte, das ganz auf dem eigenen Computer bleibt.',
  what=['Notizen sind einfache Textdateien in einem Ordner, den man selbst wählt','Kein Konto, keine Cloud, keine Bindung an das Programm','Sofortige Suche, auch bei Tausenden Notizen, und Filter nach Schlagworten','Speichert so, dass auch bei Problemen kein Text verloren geht'],
  who='Alle, die viel aufschreiben und ihre Notizen behalten wollen.',
  state='Früher Stand, noch ohne Installationspaket. Geplant sind Handschrift auf dem Tablet, Verknüpfungen und eine unendliche Zeichenfläche.'),
 dict(n='Creative Hub',k='Startzentrale',c='#4b6b8a',icon=R+'/creative-hub/crates/hub-app/assets/icon-256.png',img=['hub.png'],repo='Creative-Hub',
  one='Ein kleines Programm, das alle anderen installiert, startet und aktuell hält.',
  what=['Eine Karte pro App mit installierter und neuester Version','Installieren, starten und aktualisieren mit einem Klick, auch alle auf einmal','Prüft jeden Download, bevor er benutzt wird','Ersetzt nie eine App, die gerade läuft'],
  who='Alle, die mehr als eine App der Reihe benutzen. Der beste Einstieg.',
  state='Veröffentlicht. Apps ohne Paket (SysMon und Knowlify) zeigt der Hub schon an, installiert sie aber noch nicht.'),
]
e=html.escape
def ico(a,s):
    if a['icon']: return f'<img src="file://{a["icon"]}" style="width:{s}px;height:{s}px;border-radius:{s*.2}px">'
    return f'<div style="width:{s}px;height:{s}px;border-radius:{s*.2}px;background:{a["c"]};color:#fff;font:700 {s*.5}px/{s}px Inter;text-align:center">{a["n"][0]}</div>'
css='''@page{size:A4;margin:0}*{box-sizing:border-box;margin:0}body{font:10.6pt/1.5 Inter,sans-serif;color:#1b1f26;-webkit-print-color-adjust:exact}
.pg{width:210mm;height:297mm;padding:17mm 18mm 15mm;position:relative;page-break-after:always;overflow:hidden}.pg:last-child{page-break-after:auto}
h1{font-size:25pt;line-height:1.12;letter-spacing:-.4pt}h2{font-size:10.6pt;margin:0 0 2mm}.k{color:#666e7a}.one{font-size:14pt;line-height:1.38;margin:5mm 0 6mm;max-width:165mm}
.im{width:100%;border-radius:2.5mm;display:block;border:.3mm solid #cfd4db}.two{display:grid;grid-template-columns:1.55fr 1fr;gap:9mm;margin-top:7mm}li{margin:0 0 1.7mm}ul{padding-left:4.6mm}
.sd>div{margin-bottom:5mm}.ft{position:absolute;left:18mm;right:18mm;bottom:9mm;font-size:8.4pt;color:#7a828e;display:flex;justify-content:space-between}a{color:#1a6a8c;text-decoration:none}'''
P=[]
P.append(f'''<div class="pg" style="background:#14171c;color:#f1f3f6;padding-top:62mm"><h1 style="font-size:40pt">Acht Apps<br>für Musik, Spiele<br>und Ordnung</h1><p style="font-size:14pt;line-height:1.45;margin-top:9mm;color:#b9c0cb;max-width:140mm">Was sie können, für wen sie sind und wie sie zusammenspielen</p>
<div style="display:grid;grid-template-columns:repeat(4,1fr);gap:9mm 6mm;margin-top:32mm">{''.join(f'<div>{ico(a,58)}<div style="margin-top:2.5mm;font-weight:600">{a["n"]}</div><div style="font-size:9pt;color:#9aa3b0">{a["k"]}</div></div>' for a in apps)}</div><div class="ft" style="color:#8a93a0"><span>Stand: Dezember 2026</span></div></div>''')
rows=''.join(f'<tr><td style="padding:2.3mm 4mm 2.3mm 0">{ico(a,26)}</td><td style="font-weight:600;padding-right:6mm;white-space:nowrap">{a["n"]}</td><td>{e(a["one"])}</td><td style="text-align:right;padding-left:6mm;white-space:nowrap" class="k">{"noch kein Paket" if a["n"] in("SysMon","Knowlify") else "zum Herunterladen"}</td></tr>' for a in apps)
P.append(f'''<div class="pg"><h1>Alle auf einen Blick</h1><p class="one">Jede App funktioniert für sich allein. Alle sind kostenlos, ihr Quellcode ist offen, und sie laufen ohne Anmeldung.</p>
<table style="border-collapse:collapse;width:100%;font-size:9.8pt;line-height:1.4">{rows}</table>
<h2 style="font-size:14pt;margin:9mm 0 3mm">So spielen sie zusammen</h2><ul>
<li><b>Soundify in Musiton:</b> Musiton lädt den Synthesizer mit einem Klick und bringt eigene Klänge dafür mit.</li>
<li><b>Ambiton für Ungine:</b> Die Geräusche lassen sich schon jetzt als WAV-Dateien in Spielen verwenden. Die nächste Version gibt sie gleich als fertiges Klangpaket für Ungine aus, mit mehreren Varianten.</li>
<li><b>Timesaver für alle:</b> Er misst, ob Musiton, Soundify und Ungine flüssig laufen. So werden Ruckler gefunden, bevor sie stören.</li>
<li><b>Creative Hub als Einstieg:</b> Er installiert die Apps und hält sie aktuell.</li></ul>
<h2 style="font-size:14pt;margin:8mm 0 3mm">So geht es los</h2><p>Am einfachsten zuerst den Creative Hub laden: <a href="{G}Creative-Hub/releases/latest">github.com/spoerkfabian-oss/Creative-Hub</a>. Unter „Releases“ liegt eine Datei für Windows 10 und 11 und eine für Linux. Windows warnt beim ersten Start vor einem unbekannten Herausgeber, weil die Dateien nicht kostenpflichtig signiert sind. Mit „Weitere Informationen“ und „Trotzdem ausführen“ geht es weiter.</p><div class="ft"><span>Übersicht</span><span>2</span></div></div>''')
for i,a in enumerate(apps):
    ims=[x for x in a['img'] if os.path.exists(f'{S}/{x}')]
    if len(ims)==2: pic=f'<div style="display:grid;grid-template-columns:1fr 1fr;gap:4mm">{"".join(f"<img class=im src={x}>" for x in ims)}</div>'
    elif ims: pic=f'<img class="im" src="{ims[0]}">'
    else: pic=f'<div style="height:88mm;border-radius:2.5mm;background:{a["c"]}1c;display:flex;align-items:center;justify-content:center">{ico(a,150)}</div>'
    has=a['n'] not in('SysMon','Knowlify')
    P.append(f'''<div class="pg"><div style="display:flex;align-items:center;gap:5mm">{ico(a,52)}<div><h1>{a["n"]}</h1><div class="k">{a["k"]}</div></div></div><p class="one">{e(a["one"])}</p>{pic}
<div class="two"><div><h2>Das kann die App</h2><ul>{''.join(f'<li>{e(w)}</li>' for w in a["what"])}</ul></div><div class="sd"><div><h2>Für wen</h2>{e(a["who"])}</div><div><h2>Stand</h2>{e(a["state"])}</div><div><h2>{"Herunterladen" if has else "Quellcode"}</h2><a href="{G}{a["repo"]}{"/releases/latest" if has else ""}">github.com/spoerkfabian-oss/<wbr>{a["repo"]}</a></div></div></div><div class="ft"><span>{a["n"]}</span><span>{i+3}</span></div></div>''')
open(f'{S}/apps.html','w').write(f'<!DOCTYPE html><html lang="de"><head><meta charset="utf-8"><title>Acht Apps für Musik, Spiele und Ordnung</title><style>{css}</style></head><body>{"".join(P)}</body></html>')
