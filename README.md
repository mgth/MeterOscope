# MeterOscope

Application de mesure sur image : ouvrez une photo ou capturez depuis une caméra, définissez l'échelle, mesurez.
Écrite en Rust avec egui/eframe.

Interface en 10 langues : anglais, français, allemand, espagnol, italien, polonais, portugais (Brésil),
japonais, coréen et chinois simplifié. La langue du système est choisie par défaut ; une autre se règle
dans la barre d'état. Les traductions sont dans `crates/i18n/locales/` (une clé → un texte par fichier
JSON, l'anglais sert de référence). Conservez les paramètres entre accolades dans chaque langue,
même si leur ordre change. Pour vérifier les clés et les paramètres des dix catalogues, lancez
`cargo test --locked -p meteroscope-i18n`.

## Fonctionnalités

- **Sources** : photo (EXIF pris en compte), image collée, caméra ou microscope USB en direct
  (mesure sur le flux, réticule gradué, réglages de la caméra : exposition, gain, mise au point,
  balance des blancs, retenus par caméra — sous Linux et Windows, pas sous macOS ; capture), série de plusieurs images dans un même projet.
- **Référence** : échelle sur un segment de longueur connue, préréglages nommés, redressement
  d'une photo inclinée, correction de perspective d'une photo prise de biais, recadrage (la photo
  d'origine n'est jamais modifiée).
- **Mesures** : longueur, chemin, distance point-droite, écart entre parallèles, profil
  d'intensité (largeur entre deux bords au sous-pixel), angle, inclinaison entre deux segments,
  rectangle (droit ou incliné), surface, cercle (centre-bord ou 3 points), arc, ellipse, comptage
  par marqueurs. Statistiques par type et par groupe.
- **Annotations** : texte (sur plusieurs lignes, Maj+Entrée) et flèche.
- **Aide au tracé** : loupe, aimantation aux points remarquables, contrainte avec Maj.
- **Détection automatique** d'objets par seuillage : une surface par objet.
- **Image** : quarts de tour, miroirs, recadrage, luminosité, contraste, niveaux de gris et
  négatif propres à chaque image (appliqués aux exports ; profil et détection lisent l'image non
  réglée), barre d'échelle.
- **Exports** : CSV, image annotée, SVG, rapport PDF, copie dans le presse-papiers ; pour toute
  une série : CSV avec statistiques par groupe, images annotées PNG ou SVG, rapport PDF.

## Formats

| | Formats |
|---|---|
| Ouverture | Images PNG, JPEG, BMP, TIFF, WebP, GIF ; projet `.meteroscope` (une image ou une série) |
| Export | CSV (mesures, série, courbe de profil), image annotée PNG, SVG (image intégrée ou liée), rapport PDF ; PNG, SVG (image intégrée) et PDF aussi pour toute une série |

## Raccourcis

| Touche | Action |
|---|---|
| Ctrl+O | Ouvrir : les images s'ajoutent au travail en cours, un projet le remplace |
| Ctrl+N | Nouveau travail |
| Ctrl+V | Coller : une image s'ajoute au travail en cours, un projet copié le remplace |
| Ctrl+S / Ctrl+Maj+S | Enregistrer / enregistrer sous |
| Ctrl+E | Exporter le CSV |
| Ctrl+Z / Ctrl+Y (ou Ctrl+Maj+Z) | Annuler / rétablir (ajouts d'images et nouveau travail compris) |
| Ctrl+0 / Ctrl+1 | Ajuster à la fenêtre / taille réelle |
| F1 | Fenêtre des raccourcis clavier (liste complète, tirée des raccourcis de l'application) |
| Page préc. / Page suiv. | Image précédente / suivante de la série |
| Échap | Annuler le tracé, revenir à la sélection |
| Suppr | Supprimer les mesures sélectionnées |
| Ctrl+A | Sélectionner toutes les mesures (liste) |
| Ctrl+D | Dupliquer les mesures sélectionnées (copie décalée, même couleur et groupe) |
| Flèches / Maj+flèches | Déplacer la sélection d'un / dix pixels image ; seulement la poignée cliquée en dernier s'il y en a une |
| Entrée, double-clic | Terminer un chemin ou une surface |
| Maj / Alt (pendant le tracé) | Contraindre / sans aimantation |
| S, E, H, Q, K | Sélection, échelle, redresser, perspective, recadrer |
| L, B, D, G, W | Longueur, chemin, point-droite, parallèles, profil |
| A, I | Angle, inclinaison |
| R, O, P | Rectangle, rectangle 3 points, surface |
| C, T, U, V | Cercle, cercle 3 points, arc, ellipse |
| M, X, F | Marqueur, texte, flèche |

Molette : zoom sous le curseur ; glisser dans le vide, au bouton du milieu ou avec Espace : déplacer la vue.

## Installer

**Windows** : téléchargez `MeterOscope-<version>-setup-x64.exe` depuis la page
[Releases](https://github.com/mgth/MeterOscope/releases) (installation pour vous seul ou pour tous les
utilisateurs, association des fichiers `.meteroscope`, entrée « Ouvrir avec » pour les images),
ou le zip portable, qui se lance sans installation.

**Linux** : sur la page Releases, `meteroscope_<version>_amd64.deb` (Debian, Ubuntu…) ou
`MeterOscope-<version>-linux-x86_64.tar.gz` (toute distribution : décompresser puis `./install.sh`,
installation dans `~/.local` sans droits administrateur). Depuis les sources : après `cargo build --release -p meteroscope`, `packaging/linux/install.sh` installe pour
l'utilisateur courant l'exécutable, l'entrée de menu, les icônes et le type de fichier `.meteroscope`
(`--uninstall` pour retirer).

## Compiler

Rust ≥ 1.95.

```bash
cargo run --release -p meteroscope
```

Installeur Windows : [Inno Setup 6](https://jrsoftware.org/isinfo.php), puis, après la compilation
(la version doit être celle de `Cargo.toml` ; l'exécutable est pris dans `target\release`) :

```bash
iscc /DAppVersion=1.2.0 installer\meteroscope.iss
```

L'icône se régénère depuis ses sources SVG avec `assets/icon/generate.sh`.

### Signature des releases Windows

Les versions publiées à ce jour **ne sont pas signées** : la candidature de MeterOscope au programme
gratuit de [SignPath Foundation](https://signpath.org) n'est pas encore acceptée. Tout est prêt pour
le jour où elle le sera : `.github/workflows/windows.yml` fera alors signer l'exécutable, puis le
setup qui le contient, à chaque release (tag `v*`). Le fonctionnement, les réglages à faire et la
politique de signature sont décrits dans [SIGNING.md](SIGNING.md).

## Code signing policy

MeterOscope has applied for free code signing provided by [SignPath.io](https://about.signpath.io),
certificate by [SignPath Foundation](https://signpath.org). The application is not accepted yet:
current releases are unsigned.

- Committers, reviewers and approvers: [Mathieu GRENET](https://github.com/mgth)
- Privacy: this program will not transfer any information to other networked systems unless
  specifically requested by the user or the person installing or operating it.
- Details: [SIGNING.md](SIGNING.md)

## Soutenir le projet

Si MeterOscope vous est utile, vous pouvez soutenir son développement :

[![ko-fi](https://ko-fi.com/img/githubbutton_sm.svg)](https://ko-fi.com/mgth)

## Licence

GPL-3.0-or-later — voir [LICENSE](LICENSE). Historique des versions : [CHANGELOG.md](CHANGELOG.md).
