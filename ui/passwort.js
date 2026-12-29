"use strict";
const PasswordGuide = (() => {
  // Locally generated word suggestions draw independent uniform samples from this vocabulary.
  const words = "Abend Acker Adler Ahorn Akazie Allee Alm Alpaka Alpe Amsel Ananas Angel Anker Anorak Antenne Apfel Aprikose Aquarell Aquarium Arena Armatur Armband Asche Asphalt Aster Ast Atlas Aue Aula Auster Auto Axt Bach Backblech Backform Backofen Badewanne Bagger Balkon Ball Ballon Bambus Banane Band Bank Barke Bart Bast Batterie Bauklotz Baum Baumwolle Becher Becken Beet Beere Beil Bein Beispiel Beitel Berg Besen Besteck Beton Bett Beule Biber Biene Bild Birke Birne Bison Blatt Blauwal Blech Bleistift Blende Blitz Block Blume Bluse Bohne Boje Bogen Bohrer Bolzen Bonbon Boot Bord Borke Borste Brandung Braten Brett Brezel Brief Brille Brokat Brot Brunnen Brust Buche Buch Bude Buffet Bulle Bumerang Bund Bunker Burg Busch Butter Button Campingbus Cappuccino Cello Cent Chamäleon Champignon Chor Clown Cockpit Comic Couch Couscous Creme Curry Dach Dachs Dackel Dampf Damm Dattel Dauerlauf Daumen Daune Decke Deckel Degen Deich Delfin Delle Dinkel Diwan Docht Dock Dogge Dom Domino Donner Dose Drachen Draht Draußen Drehbank Dreieck Dreirad Drescher Drossel Drucker Duft Düne Dunkelheit Duo Durst Dusche Düse Ebbe Eber Efeu Egge Eichhörnchen Eichel Eiche Eiderdaune Eierbecher Eimer Eingang Einrad Eis Eisberg Eisblume Eisvogel Eisen Elch Elefant Ellbogen Elster Emaille Ente Erbse Erde Erdbeere Esel Esche Espresso Estrich Etage Eule Euro Euter Fabrik Fach Fackel Faden Fahne Fahrrad Fähre Falke Falle Falter Familie Farbe Farn Fass Feder Feige Feile Feld Feldweg Fell Felsen Fenster Ferien Fernglas Ferse Fest Fett Feuer Fichte Fieber Figur Film Filter Finger Fink Finne Firma First Fisch Flamme Flasche Flaum Flechte Fledermaus Fleck Fliege Fliese Flöte Floh Floß Flügel Flur Fluss Fohlen Folie Forelle Form Foto Fracht Fragezeichen Fransen Frau Frettchen Frikadelle Frosch Frost Frucht Fuchs Fuge Fühler Füller Funk Funke Furche Fuß Fußball Futter Gabel Gabelstapler Gans Garage Garn Garnele Garten Gasse Gast Gaube Gebäck Gebäude Gebirge Gefieder Geige Gelee Geweih Gewinde Gewitter Gewürz Giebel Gießkanne Giraffe Gitarre Gitter Glas Glasur Gleis Glocke Glut Gnom Gold Gondel Gorilla Gras Gräte Graben Granat Granit Grapefruit Grashalm Grille Griff Grube Gruß Gummiband Gurke Gurt Gürtel Guss Haar Hacke Hafen Hafer Hagel Hahn Hai Haken Halbmond Halle Hals Halstuch Hammer Hamster Hand Handschuh Hang Harfe Harke Harz Hase Haselnuss Haube Hauch Haus Haut Hebel Hecht Hecke Heft Heidelbeere Hefe Heide Helm Hemd Hengst Henne Herd Herbst Hering Herz Heu Himmel Himbeere Hirsch Hirse Hitze Hobel Hocker Hof Holz Honig Hopfen Horizont Horn Hose Hotel Hubschrauber Huf Hügel Huhn Hülle Hummel Hummer Humor Hund Hunger Hürde Hut Hütte Hyäne Ibis Igel Iglu Imbiss Imker Ingwer Insel Iris Irrgarten Jacke Jacht Jackett Jäger Jahrmarkt Jasmin Jeans Joghurt Joker Jongleur Jubel Jugendstil Juwel Kabel Kabine Kachel Kader Kaffee Käfig Kahn Kakao Kaktus Kalb Kalender Kalk Kamera Kamel Kamin Kamm Kammer Kaninchen Kanne Kanu Kante Kapelle Kapitän Kappe Kapuze Karawane Karamell Kardamom Karpfen Karotte Karre Karte Kartoffel Karussell Käse Kasse Kastanie Kasten Kater Katze Kaugummi Kauz Kegel Keks Kelch Keller Kelle Keramik Kern Kerze Kessel Kette Kies Kiesel Kiefer Kirsche Kissen Kiste Kittel Kiwi Klang Klappe Klavier Klee Kleid Klemme Klippe Klotz Knick Knie Knolle Knopf Knospe Knoten Knödel Koala Koffer Kohl Kolben Kolibri Kompass Konfetti Konsole Kontur Kopf Koralle Korb Kordel Kork Korn Körper Krabbe Kran Kranich Kranz Krater Kraut Krawatte Krebs Kreide Kreis Kresse Kreuz Krimi Krone Krug Krume Kuchen Küche Kugel Kuh Kulisse Kümmel Kunde Kupfer Kuppel Kurbel Kürbis Kurve Kuss Kutsche Küste Lachs Lack Laden Lager Laterne Laub Lauch Lauge Laus Lavendel Lawine Leder Lehm Leine Leiter Lerche Lesezeichen Leuchtturm Licht Liege Lift Likör Lilie Limette Linde Lineal Linse Lippe Liste Litfaßsäule Loch Löffel Loge Lok Lolli Lorbeer Lotse Löwe Luft Lupe Luchs Magen Magnet Mähne Mai Mais Makrele Maler Malve Mandel Mango Mantel Mappe Marder Marille Markt Marmor Marone Masche Maske Mast Matte Mauer Maulwurf Maus Medaille Meer Mehl Meile Meise Melodie Melone Menge Messe Messer Metall Meteor Miete Milch Mimik Minze Minute Mischer Möbel Moos Moor Mofa Mohn Molch Mole Moment Mond Monitor Motor Möwe Mulde Mühle Münze Murmel Mütze Muschel Musik Muskat Muster Nabel Nachbar Nacht Nadel Nagel Naht Name Nase Nashorn Natur Nebel Nelke Neonlicht Nerz Nest Netz Nichte Niete Nilpferd Nische Nixe Nudel Nuss Nylon Oase Oberarm Obst Ofen Oger Ohr Ocker Öl Olive Oma Onkel Oper Orange Orchester Orchidee Orgel Ort Otter Oval Ozean Paar Paddel Päckchen Paket Palme Panda Papier Paprika Papagei Park Parkett Passat Paste Pause Pavillon Pech Pelikan Pelz Perle Petersilie Pfad Pfahl Pfanne Pfau Pfeffer Pfeife Pfeil Pferd Pfirsich Pflanze Pflaster Pflaume Pflug Pfote Pfund Pilger Pille Pilot Pilz Pinguin Pinie Pinsel Pipette Piste Pizza Plakat Planet Platte Platz Pneu Pocke Poesie Polster Pomelo Pony Pore Portier Portion Postkarte Pott Praxis Prisma Probe Prospekt Pudel Pudding Puder Pult Puls Pumpe Punkt Puppe Puzzle Pyramide Qualle Quark Quaste Quelle Querflöte Quirl Quitte Rabatt Rabe Rad Radieschen Rahmen Rakete Rampe Rand Ranke Ranzen Raps Rasen Raspel Rast Rat Rauhreif Raupe Rauch Raum Raute Rebe Rechen Regal Regen Regenbogen Reh Reif Reifen Reihe Reis Reise Reiter Rekord Reling Rentier Rezept Riegel Riese Riff Rille Rind Ring Rippe Riss Ritter Robbe Roboter Rochen Rock Roggen Rohr Rolle Roman Rose Rosine Rost Rotkehlchen Rubin Ruder Ruf Rübe Rucksack Rudel Ruhe Rumpf Runde Rutsche Saal Saat Sache Sack Saft Sage Sahne Saite Salat Salbei Saibling Salz Same Sand Sandale Sandburg Sanduhr Sarg Satin Sattel Saum Schacht Schachtel Schal Schale Schall Schalter Schaum Schaufel Schaufenster Schaukel Schecke Schere Scheibe Schelle Schenkel Schiff Schilf Schild Schildkröte Schirm Schlitten Schlange Schleife Schleuse Schloss Schlüssel Schmelze Schnecke Schnee Schneide Scholle Schopf Schornstein Schraube Schrank Schreck Schrei Schritt Schrift Schubfach Schuh Schule Schulter Schuppe Schürze Schüssel Schwan Schwanz Schweiß Schwert Schwung See Segel Sehne Seide Seife Seil Seite Sekunde Sellerie Senf Sense Sessel Setzkasten Sichel Sieb Siegel Silber Sirup Sitz Ski Socke Sofa Sohle Sommer Sonne Sorbet Spalt Spange Spaten Spatz Specht Speiche Spiegel Spiel Spieß Spindel Spinat Spitze Sport Sprung Spule Spur Stab Stahl Stall Stamm Stange Stapel Stativ Staub Staudamm Stein Stempel Stern Stiel Stift Stille Stirn Stoff Stollen Storch Straße Strauch Strauß Streifen Stroh Strudel Stufe Stuhl Stunde Sturm Suppe Sumpf Tabak Tafel Takt Tal Tanne Tanz Tapete Tasche Tasse Taste Tau Taube Taucher Taxi Tee Teich Teig Teil Teller Tempo Tennis Teppich Termin Theater Tier Tiger Tinte Tisch Toast Tofu Tomate Tonne Topf Tor Torte Tour Traktor Tram Trapez Traube Traum Treppe Trichter Trommel Tropfen Tuch Tulpe Tunnel Tür Turm Tüte Ufer Uhr Ulme Umhang Umriss Umweg Unke Urlaub Uhu Unterholz Vase Veilchen Ventil Veranda Verband Verkehr Vers Vesper Vieh Viereck Villa Viola Violine Visier Vlies Vogel Vulkan Waage Wabe Wachs Waffel Wagen Wal Wald Walküre Walnuss Wand Wanne Wappen Ware Wärme Wasser Watte Webstuhl Weg Weide Weihe Weile Wein Welle Welt Werkstatt Werkstück Wespe Wetter Wichtel Widder Wiese Wind Wimpel Winkel Winter Wirbel Wissen Wolle Wolf Wolke Wort Wunde Würfel Wurst Wurzel Yacht Yoga Zacken Zahn Zange Zapfen Zauber Zaun Zebra Zecke Zehe Zeichen Zeile Zelle Zelt Zement Zepter Zettel Zeug Ziegel Ziege Zimt Zink Zinn Zirkel Zitrone Zobel Zoo Zucker Zug Zunge Zupfer Zweig Zwiebel Zwirn".split(" ");
  const normalize = s => s.normalize("NFKD").toLowerCase().replace(/\p{M}/gu,"").replaceAll("ß","ss");
  const common = new Set(("passwort password passphrase passcode pa55word administrator admin login welcome willkommen qwertz qwerty " +
    "letmein secret geheim test hallo hello schatz schatzi sommer winter familie computer internet sonne kennwort zugang " +
    "monkey dragon iloveyou ichliebedich sunshine abcdefg football sicherheit changeme manager master princess " +
    "mustermann beispiel deutschland bayern sionimailstudio sioni schalke borussia bayernmunchen entsperren " +
    "gott passw0rd standard superuser root liebe schokolade sommerferien passwortschutz correcthorsebatterystaple").split(/\s+/));
  const dictionary = new Set(words.map(normalize));
  const walks = ["abcdefghijklmnopqrstuvwxyz","01234567890","1234567890","qwertzuiop","qwertyuiop","asdfghjkl","yxcvbnm","zxcvbnm","qaywsxedcrfvtgb","qazwsxedcrfvtgb"];
  const levels = I18n.table(() => ([I18n.translate("Noch keine Eingabe"),I18n.translate("Unsicher"),I18n.translate("Schwach"),I18n.translate("Mittel"),I18n.translate("Stark"),I18n.translate("Sicher")]));
  const colors = ["#768697","#f47779","#f39b69","#e8bf65","#a1d87e","#69d5a1"];
  const intro = I18n.translate("Mehrere unabhängige Wörter ergeben eine gut merkbare Passphrase.");
  const better = I18n.translate("Weitere unabhängige Wörter machen dein Passwort schwerer zu erraten.");
  function strength(value) {
    if (!value) return [0,intro];
    const text = normalize(value.slice(0,256));
    const chars = Array.from(text);
    const compact = text.replace(/[^\p{L}\p{N}]/gu,"");
    const substitutions = {"@":"a","4":"a","3":"e","1":"i","!":"i","0":"o","5":"s","$":"s","7":"t"};
    const stem = text.replace(/^[\d\W_]+|[\d\W_]+$/g,"").replace(/[@431!05$7]/g,c=>substitutions[c]);
    const tokens = text.match(/\p{L}+/gu) || [];
    const uniqueWords = new Set(tokens.filter(token=>token.length>=2)).size;
    const personal = state.accounts.flatMap(a=>[a.name || "", (a.email || "").split("@")[0]])
      .map(normalize).filter(token=>token.length>=3);
    const normalizedStem=stem.replace(/[^a-z]/g,"");
    if (common.has(compact) || common.has(normalizedStem) || personal.includes(stem) ||
        /^(?:password|passwort|kennwort|qwert[zy]|willkommen|ichliebedich|iloveyou)(?:\d|[^a-z]|$)/.test(text))
      return [1,I18n.translate("Häufige Passwörter und persönliche Namen lassen sich leicht erraten.")];
    const symbols = new Set(chars).size;
    const sequence = compact.length>=3 && walks.some(w=>w.includes(compact) || [...w].reverse().join("").includes(compact));
    const repeated = /^(.{1,48})\1+$/su.test(compact || text) || /(.)\1{4,}/su.test(text) && symbols<=6;
    if (symbols<=2 || sequence || repeated || /^\s+$/u.test(text))
      return [1,I18n.translate("Ersetze Folgen oder Wiederholungen durch voneinander unabhängige Wörter.")];
    if (chars.length<6) return [1,better];
    if (/^(\d{4}[-./ ]\d{1,2}[-./ ]\d{1,2}|\d{1,2}[-./ ]\d{1,2}[-./ ]\d{2,4})$/.test(text) ||
        /^\d{6,8}$/.test(text)) return [1,I18n.translate("Daten und kurze Zahlenfolgen sind leicht zu erraten.")];
    if (dictionary.has(normalizedStem) || (tokens.length>1 && uniqueWords<2))
      return [2,I18n.translate("Ein einzelnes Wort wird stärker, wenn du es mit anderen Wörtern kombinierst.")];
    if (chars.length<10) return [2,better];
    if (uniqueWords>=5 && chars.length>=23) return [5,I18n.translate("Verwende dieses Passwort ausschließlich für Sioni Mail Studio.")];
    if (uniqueWords>=3 && chars.length>=17) return [4,I18n.translate("Ein weiteres unabhängiges Wort kann deine Passphrase noch stärken.")];
    if (chars.length>=20 && symbols>=11 && /[^\p{L}\s]/u.test(text)) return [5,I18n.translate("Verwende dieses Passwort ausschließlich für Sioni Mail Studio.")];
    if (chars.length>=15 && symbols>=8) return [4,I18n.translate("Die Länge hilft. Nutze das Passwort ausschließlich für dieses Profil.")];
    return [3,better];
  }
  function suggestion() {
    const cap = Math.floor(0x100000000/words.length)*words.length;
    const sampled = new Uint32Array(1), picked = [];
    while (picked.length<6) {
      crypto.getRandomValues(sampled);
      if (sampled[0]<cap) picked.push(words[sampled[0]%words.length]);
    }
    return picked.join(" ");
  }
  function attach(body,input) {
    const bindings={onUse:null};
    const label=input.closest("label"), shell=document.createElement("div");
    const line=document.createElement("div");line.className="pw-entry";
    // Keep the input's label separate from the visibility toggle for assistive technology.
    input.id="new-app-password";label.htmlFor=input.id;
    label.after(line);line.append(input);
    const reveal=ib(I18n.translate("Passwort anzeigen"),"eye",()=>{
      const visible=input.type==="password";
      input.type=visible?"text":"password";
      reveal.setAttribute("aria-pressed",String(visible));
      reveal.setAttribute("aria-label",visible?I18n.translate("Passwort verbergen"):I18n.translate("Passwort anzeigen"));
      reveal.title=reveal.getAttribute("aria-label");reveal.innerHTML=icon(visible?"eye_off":"eye");
    });
    reveal.classList.add("pw-reveal");reveal.setAttribute("aria-pressed","false");line.append(reveal);
    label.classList.add("pw-input-label");
    shell.className="pw-guide";
    shell.innerHTML=I18n.html('<div class="pw-meter-head"><span>Geschätzte Passwortstärke</span><strong class="pw-level" aria-live="polite"></strong></div>')+
      I18n.html('<div class="pw-meter" role="meter" aria-label="Geschätzte Passwortstärke" aria-valuemin="0" aria-valuemax="5"><span></span></div>')+
      '<p class="pw-tip" id="pw-tip"></p>';
    body.append(shell);
    input.setAttribute("aria-describedby","pw-tip");
    const meter=shell.querySelector(".pw-meter"), level=shell.querySelector(".pw-level"), tip=shell.querySelector(".pw-tip");
    const update=()=>{
      const [score,hint]=strength(input.value);
      shell.style.setProperty("--pw-color",colors[score]);
      shell.style.setProperty("--pw-fill",String([0,16,36,56,79,100][score])+"%");
      meter.setAttribute("aria-valuenow",String(score));meter.setAttribute("aria-valuetext",levels[score]);
      if(level.textContent!==levels[score]) level.textContent=levels[score];
      tip.textContent=hint;
    };
    input.addEventListener("input",update);update();
    const offer=document.createElement("div");offer.className="pw-offer";body.append(offer);
    const sample=document.createElement("div");sample.className="pw-sample";sample.hidden=true;
    const output=document.createElement("output");output.setAttribute("aria-label",I18n.translate("Vorgeschlagene Wortfolge"));
    const show=button(I18n.translate("Wortfolge vorschlagen"),"refresh",()=>{
      output.textContent=suggestion();sample.hidden=false;show.setAttribute("aria-expanded","true");
    },"pw-suggest");show.setAttribute("aria-expanded","false");
    const use=button(I18n.translate("Übernehmen"),"check",()=>{
      input.value=output.textContent;input.dispatchEvent(new Event("input"));
      sample.hidden=true;output.textContent="";show.setAttribute("aria-expanded","false");bindings.onUse?.();
    });
    sample.append(output,use);offer.append(show,sample);
    return bindings;
  }
  return {attach};
})();
