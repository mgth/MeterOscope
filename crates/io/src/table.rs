//! Tableau des mesures : CSV (séparateurs selon la langue) et texte tabulé (presse-papiers).

use meteroscope_i18n::tr;
use meteroscope_core::groups::KindStats;
use meteroscope_core::{Document, Quantity, Shape, series_groups, series_summary, series_summary_by_group};

pub use meteroscope_core::measure::format_precise;

/// Colonnes de grandeurs, dans l'ordre du tableau.
const COLUMNS: [Quantity; 13] = [
    Quantity::Length,
    Quantity::Angle,
    Quantity::Area,
    Quantity::Perimeter,
    Quantity::Width,
    Quantity::Height,
    Quantity::Diameter,
    Quantity::Radius,
    Quantity::Distance,
    Quantity::MajorAxis,
    Quantity::MinorAxis,
    Quantity::ArcLength,
    Quantity::Chord,
];

/// Unité d'une grandeur pour l'étalonnage du document.
fn unit_of(doc: &Document, q: Quantity) -> String {
    match q {
        Quantity::Angle => "°".to_owned(),
        Quantity::Area => doc.calibration.area_unit(),
        _ => doc.calibration.length_unit().to_owned(),
    }
}

/// Colonnes de grandeurs dans les lignes de `measurement_rows` : entre le
/// nom et le type d'un côté, X, Y et le groupe de l'autre.
pub(crate) fn quantity_columns() -> std::ops::Range<usize> {
    2..2 + COLUMNS.len()
}

/// Lignes du tableau des mesures (en-tête compris), cellules brutes.
pub(crate) fn measurement_rows(doc: &Document) -> Vec<Vec<String>> {
    let mut header = vec![tr!("table.name").to_owned(), tr!("item.type").to_owned()];
    header.extend(COLUMNS.iter().map(|q| format!("{} ({})", q.label(), unit_of(doc, *q))));
    header.extend(["X (px)".to_owned(), "Y (px)".to_owned(), tr!("table.group").to_owned()]);
    let mut rows = vec![header];
    // Les annotations (texte, flèche) ne sont pas des mesures.
    for m in doc.measurements.iter().filter(|m| !m.shape.kind().is_annotation()) {
        let mut row = vec![m.name.clone(), m.shape.kind().label().to_owned()];
        let values = m.shape.values(&doc.calibration);
        for q in COLUMNS {
            row.push(values.iter().find(|v| v.quantity == q).map(|v| format_precise(v.value)).unwrap_or_default());
        }
        match &m.shape {
            Shape::Marker { p } => row.extend([format_precise(p.x), format_precise(p.y)]),
            _ => row.extend([String::new(), String::new()]),
        }
        row.push(m.group.clone());
        rows.push(row);
    }
    rows
}

/// Cellules d'une ligne de statistiques : type, grandeur, unité, n, moyenne,
/// écart-type, min, max. L'écart-type d'une seule valeur n'existe pas : « — ».
pub(crate) fn stats_cells((kind, q, unit, s): &KindStats) -> Vec<String> {
    vec![
        kind.label().to_owned(),
        q.label().to_owned(),
        unit.clone(),
        s.n.to_string(),
        format_precise(s.mean),
        s.std_dev().map_or_else(|| "—".to_owned(), format_precise),
        format_precise(s.min),
        format_precise(s.max),
    ]
}

/// Statistiques d'un ou plusieurs documents (une image, ou toute une
/// série), découpées comme tous les tableaux et le panneau les présentent :
/// une seule section sans titre s'il n'y a aucun groupe, sinon une section
/// par groupe (« sans groupe » en dernier). Sections vides omises.
pub fn stats_sections(docs: &[&Document]) -> Vec<(Option<String>, Vec<KindStats>)> {
    if series_groups(docs).is_empty() {
        let all = series_summary(docs.iter().copied());
        return if all.is_empty() { vec![] } else { vec![(None, all)] };
    }
    series_summary_by_group(docs)
        .into_iter()
        .map(|(g, stats)| (Some(if g.is_empty() { tr!("group.ungrouped").to_owned() } else { g }), stats))
        .collect()
}

/// Bloc statistiques des tableaux CSV, pour une image comme pour toute la
/// série : en-tête, sections par groupe, nombre de marqueurs, (série :
/// nombre d'images), puis l'échelle — une seule ligne si toutes les images
/// ont la même, sinon une par image, avec son nom.
pub(crate) fn stats_rows(images: &[(String, &Document)], series: bool) -> Vec<Vec<String>> {
    let docs: Vec<&Document> = images.iter().map(|(_, d)| *d).collect();
    let mut rows: Vec<Vec<String>> = vec![
        [tr!("stats.title"), tr!("table.quantity"), tr!("calib.unit"), "n", tr!("stats.mean"), tr!("stats.std_dev"), tr!("stats.min"), tr!("stats.max")]
            .map(str::to_owned)
            .to_vec(),
    ];
    for (group, stats) in stats_sections(&docs) {
        if let Some(g) = group {
            rows.push(vec![tr!("table.group").to_owned(), g]);
        }
        rows.extend(stats.iter().map(stats_cells));
    }
    let markers: usize = docs.iter().map(|d| d.marker_count()).sum();
    rows.push(vec![tr!("table.marker_count").to_owned(), markers.to_string()]);
    if series {
        rows.push(vec![tr!("table.image_count").to_owned(), images.len().to_string()]);
    }
    rows.push(vec![]);
    let scale = |doc: &Document| match &doc.calibration.scale {
        Some(s) => vec![format_precise(s.units_per_px), format!("{}/px", s.unit)],
        None => vec![tr!("table.uncalibrated").to_owned()],
    };
    let same = docs.windows(2).all(|w| w[0].calibration == w[1].calibration);
    for (name, doc) in images.iter().take(if same { 1 } else { images.len() }) {
        let mut row = vec![tr!("panel.scale").to_owned()];
        if !same {
            row.push(name.clone());
        }
        row.extend(scale(doc));
        rows.push(row);
    }
    rows
}

/// Séparateur de champs CSV adapté au séparateur décimal de la langue.
pub fn csv_separator() -> char {
    if meteroscope_i18n::decimal_separator() == ',' { ';' } else { ',' }
}

/// Champ CSV : entre guillemets si nécessaire, guillemets doublés.
pub(crate) fn csv_field(s: &str, sep: char) -> String {
    if s.contains([sep, '"', '\n', '\r']) || s.starts_with(' ') || s.ends_with(' ') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_owned()
    }
}

/// Champ tabulé : tabulations et retours à la ligne remplacés par des espaces.
pub(crate) fn tsv_field(s: &str) -> String {
    s.replace(['\t', '\n', '\r'], " ")
}

pub fn csv_string(doc: &Document) -> String {
    // Virgule décimale → « ; » entre les champs (tableurs européens), sinon « , ».
    let sep = csv_separator();
    let mut out = String::from("\u{feff}");
    let mut push = |rows: Vec<Vec<String>>| {
        for r in rows {
            out.push_str(&r.iter().map(|f| csv_field(f, sep)).collect::<Vec<_>>().join(&sep.to_string()));
            out.push_str("\r\n");
        }
    };
    push(measurement_rows(doc));
    push(vec![vec![]]);
    push(stats_rows(&[(String::new(), doc)], false));
    out
}

pub fn clipboard_table(doc: &Document) -> String {
    let mut out = String::new();
    for r in measurement_rows(doc) {
        out.push_str(&r.iter().map(|f| tsv_field(f)).collect::<Vec<_>>().join("\t"));
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use meteroscope_core::Pt;

    #[test]
    fn precise_numbers() {
        meteroscope_i18n::set_language("fr");
        assert_eq!(format_precise(0.0), "0");
        assert_eq!(format_precise(-0.0), "0");
        assert_eq!(format_precise(5.0), "5");
        assert_eq!(format_precise(1.0 / 3.0), "0,333333");
        assert_eq!(format_precise(123.456789), "123,457");
        assert_eq!(format_precise(1234567.89), "1234568");
        assert_eq!(format_precise(-0.000123456789), "-0,000123457");
        assert_eq!(format_precise(f64::NAN), "");
    }

    #[test]
    fn csv_escaping() {
        meteroscope_i18n::set_language("fr");
        assert_eq!(csv_field("a;b", ';'), "\"a;b\"");
        assert_eq!(csv_field("dit \"x\"", ';'), "\"dit \"\"x\"\"\"");
        assert_eq!(csv_field("simple", ';'), "simple");
        // Point décimal : virgule entre les champs.
        assert_eq!(csv_field("a,b", ','), "\"a,b\"");
        assert_eq!(csv_field("a;b", ','), "a;b");
        assert_eq!(tsv_field("a\tb\nc"), "a b c");
    }

    fn sample() -> Document {
        let mut d = Document::new();
        d.add(Shape::Length { a: Pt::new(0., 0.), b: Pt::new(30., 40.) });
        d.add(Shape::Length { a: Pt::new(0., 0.), b: Pt::new(0., 100.) });
        d.add(Shape::Rect { a: Pt::new(0., 0.), b: Pt::new(20., 10.), angle: 0.0 });
        d.add(Shape::Angle { a: Pt::new(10., 0.), vertex: Pt::new(0., 0.), b: Pt::new(0., 10.) });
        d.add(Shape::Marker { p: Pt::new(12.5, 7.0) });
        let id = d.add(Shape::Marker { p: Pt::new(3.0, 4.0) });
        d.get_mut(id).unwrap().name = "Point; \"spécial\"".to_owned();
        d.calibration.set_from_reference(10.0, 1.0, "mm");
        d
    }

    #[test]
    fn csv_exact() {
        meteroscope_i18n::set_language("fr");
        let expected = "\u{feff}\
Nom;Type;Longueur (mm);Angle (°);Aire (mm²);Périmètre (mm);Largeur (mm);Hauteur (mm);Diamètre (mm);Rayon (mm);Distance (mm);Grand axe (mm);Petit axe (mm);Longueur d'arc (mm);Corde (mm);X (px);Y (px);Groupe\r\n\
Longueur 1;Longueur;5;;;;;;;;;;;;;;;\r\n\
Longueur 2;Longueur;10;;;;;;;;;;;;;;;\r\n\
Rectangle 1;Rectangle;;;2;6;2;1;;;;;;;;;;\r\n\
Angle 1;Angle;;90;;;;;;;;;;;;;;\r\n\
Marqueur 1;Marqueur;;;;;;;;;;;;;;12,5;7;\r\n\
\"Point; \"\"spécial\"\"\";Marqueur;;;;;;;;;;;;;;3;4;\r\n\
\r\n\
Statistiques;Grandeur;Unité;n;Moyenne;Écart-type;Min;Max\r\n\
Longueur;Longueur;mm;2;7,5;3,53553;5;10\r\n\
Angle;Angle;°;1;90;—;90;90\r\n\
Rectangle;Aire;mm²;1;2;—;2;2\r\n\
Nombre de marqueurs;2\r\n\
\r\n\
Échelle;0,1;mm/px\r\n";
        assert_eq!(csv_string(&sample()), expected);
    }

    #[test]
    fn clipboard_exact() {
        meteroscope_i18n::set_language("fr");
        let t = clipboard_table(&sample());
        assert!(!t.starts_with('\u{feff}'));
        let lines: Vec<&str> = t.lines().collect();
        assert_eq!(lines.len(), 7);
        assert_eq!(lines[1], "Longueur 1\tLongueur\t5\t\t\t\t\t\t\t\t\t\t\t\t\t\t\t");
        assert_eq!(lines[6], "Point; \"spécial\"\tMarqueur\t\t\t\t\t\t\t\t\t\t\t\t\t\t3\t4\t");
    }

    #[test]
    fn annotations_hors_tableau() {
        meteroscope_i18n::set_language("fr");
        let mut d = sample();
        d.add(Shape::Text { p: Pt::new(1., 1.), text: "note".into() });
        d.add(Shape::Arrow { a: Pt::new(0., 0.), b: Pt::new(5., 5.), text: "ici".into() });
        assert_eq!(csv_string(&d), csv_string(&sample()));
        assert_eq!(clipboard_table(&d), clipboard_table(&sample()));
    }

    #[test]
    fn csv_avec_groupes() {
        meteroscope_i18n::set_language("fr");
        let mut d = sample();
        let ids: Vec<u64> = d.measurements.iter().map(|m| m.id).collect();
        d.set_group(&ids[..2], "Pièce A");
        d.set_group(&ids[4..5], "Lot; 2");
        let s = csv_string(&d);
        assert!(s.contains("Longueur 1;Longueur;5;;;;;;;;;;;;;;;Pièce A\r\n"), "{s}");
        assert!(s.contains("Rectangle 1;Rectangle;;;2;6;2;1;;;;;;;;;;\r\n"));
        assert!(s.contains("Marqueur 1;Marqueur;;;;;;;;;;;;;;12,5;7;\"Lot; 2\"\r\n"));
        assert!(clipboard_table(&d).lines().nth(2).unwrap().ends_with("\tPièce A"));
        // Statistiques par groupe, comme au rapport PDF.
        let stats = s.split("Statistiques;").nth(1).unwrap();
        let expected = "Grandeur;Unité;n;Moyenne;Écart-type;Min;Max\r\n\
Groupe;Pièce A\r\n\
Longueur;Longueur;mm;2;7,5;3,53553;5;10\r\n\
Groupe;Sans groupe\r\n\
Angle;Angle;°;1;90;—;90;90\r\n\
Rectangle;Aire;mm²;1;2;—;2;2\r\n\
Nombre de marqueurs;2\r\n";
        assert!(stats.starts_with(expected), "{stats}");
    }

    #[test]
    fn uncalibrated() {
        meteroscope_i18n::set_language("fr");
        let mut d = Document::new();
        d.add(Shape::Circle { center: Pt::new(0., 0.), edge: Pt::new(10., 0.) });
        let s = csv_string(&d);
        assert!(s.contains("Diamètre (px)") && s.contains("Aire (px²)"));
        assert!(s.contains("Cercle 1;Cercle;;;314,159;62,8319;;;20;10;;;;;;;;\r\n"));
        assert!(s.ends_with("Échelle;non étalonnée (mesures en pixels)\r\n"));
    }

    #[test]
    fn colonnes_nouvelles_formes() {
        meteroscope_i18n::set_language("fr");
        let mut d = Document::new();
        d.add(Shape::PointLine { a: Pt::new(0., 0.), b: Pt::new(10., 0.), p: Pt::new(20., 30.) });
        d.add(Shape::Parallel { a: Pt::new(0., 0.), b: Pt::new(0., 10.), p: Pt::new(4., 3.) });
        d.add(Shape::Ellipse { center: Pt::new(0., 0.), a: Pt::new(10., 0.), b: Pt::new(0., 5.) });
        d.add(Shape::Arc { a: Pt::new(10., 0.), m: Pt::new(0., 10.), b: Pt::new(-10., 0.) });
        let s = csv_string(&d);
        // Distance, puis grand axe, petit axe, aire et périmètre, puis rayon, longueur d'arc, angle et corde ; Groupe vide en dernier.
        assert!(s.contains("Distance point-droite 1;Distance point-droite;;;;;;;;;30;;;;;;;\r\n"), "{s}");
        assert!(s.contains("Écart entre parallèles 1;Écart entre parallèles;;;;;;;;;4;;;;;;;\r\n"), "{s}");
        assert!(s.contains("Ellipse 1;Ellipse;;;157,08;48,4422;;;;;;20;10;;;;;\r\n"), "{s}");
        assert!(s.contains("Arc 1;Arc;;180;;;;;;10;;;;31,4159;20;;;\r\n"), "{s}");
        // Statistiques par type sur la valeur principale.
        assert!(s.contains("Ellipse;Grand axe;px;1;20;—;20;20\r\n") && s.contains("Arc;Rayon;px;1;10;—;10;10\r\n"), "{s}");
    }
}
