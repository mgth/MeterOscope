# Historique des versions

## À paraître

### Correction

- Les traductions conservent les accolades dans les valeurs insérées. Par exemple,
  « Piste {n} » reste intact même si le message contient aussi un paramètre `{n}`.
- Dans `fill`, les noms de paramètres doivent être non vides et sans espaces ni accolades.
  Si un argument est donné plusieurs fois, la dernière valeur est retenue.

## 1.2.0 — 2026-12-01

### Nouveautés

**Mesures et outils**
- Quatre nouvelles mesures : distance d'un point à une droite (D), écart entre deux parallèles (G),
  ellipse (V) et arc de cercle par trois points (U).
- Profil d'intensité (W) : un segment tracé en travers d'un trait ou d'une fente donne la courbe
  d'intensité et la largeur entre deux bords repérés au sous-pixel ; courbe exportable en CSV.
- Inclinaison (I) : angle de 0 à 90° entre deux segments éloignés.
- Rectangles inclinés : poignée de rotation, et nouvel outil rectangle par trois points (O).
- Annotations : texte (X) et flèche (F), saisis directement sur l'image ; Maj+Entrée passe à la
  ligne, et le texte garde ses lignes à l'écran comme dans l'image annotée, le SVG et le PDF.
- Palette regroupée : les outils semblables partagent un bouton, chacun garde son raccourci ;
  l'outil montré par chaque groupe est retenu d'un lancement à l'autre. Un appui long (ou un clic
  droit) sur le bouton ouvre le groupe : on glisse jusqu'à l'outil voulu et on relâche dessus, ou
  on relâche sur place et on clique l'outil.
- Épaisseur des traits réglable dans la barre d'état.
- Aimantation : pendant le tracé, le point s'accroche aux points remarquables des autres mesures
  (coins, milieux, centres, intersections) ; Alt pour s'en passer.

**Préparer l'image**
- Redresser (H) : un segment tracé devient horizontal ou vertical ; quatre filtres de
  reconstruction au choix (menu Image).
- Correction de perspective (Q) : on clique les quatre coins d'un objet rectangulaire photographié
  de biais, la photo est reprojetée et les mesures deviennent justes dans son plan. Tant que la
  correction n'est pas validée, les coins se retouchent en les faisant glisser (avec la loupe et
  l'aimantation), la fenêtre des dimensions restant ouverte dans un coin.
- Recadrer (K, menu Image) : un rectangle tracé sur l'image, ou le rectangle sélectionné, devient
  l'image de travail. Mesures, échelle (inchangée en unités par pixel), redressement, perspective et
  barre d'échelle suivent ; une mesure qui sort du cadre est gardée. Un cadre tracé sur une photo
  redressée donne une image droite. La photo d'origine n'est jamais modifiée : le recadrage est
  enregistré dans le projet et rejoué à l'ouverture. Corriger ou retirer la perspective retire le
  recadrage (pris dans l'ancienne image corrigée), avec un message ; Ctrl+Z rend les deux. Refusé
  sur le flux de la caméra.
- Luminosité, contraste, niveaux de gris et négatif propres à chaque image (menu Image) :
  enregistrés dans le projet, annulables (un pas par geste de curseur), appliqués à l'écran et à
  tous les exports de l'image (PNG, copie, SVG intégré, PDF, exports de série). Profil d'intensité
  et détection lisent toujours l'image non réglée.
- Détection automatique d'objets par seuillage (bouton Détecter) : réglage du seuil avec aperçu en
  direct, une surface créée par objet.
- Barre d'échelle sur l'image, dans le coin choisi, identique à l'écran et à l'export.

**Organiser les mesures**
- Série d'images : plusieurs images dans un même projet, bande de vignettes, échelle commune,
  CSV et statistiques de toute la série (par groupe aussi), rapport PDF de série (chaque image
  commence sur une nouvelle page, puis vient la synthèse), images annotées PNG ou SVG (photo
  intégrée) de toute la série.
- Ouvrir ajoute : Ctrl+O, fichiers récents, glisser-déposer, Ctrl+V et capture caméra ajoutent
  l'image au travail en cours ; un projet le remplace ; « Nouveau travail » (Ctrl+N) repart de zéro.
- Groupes de mesures, liste et statistiques par groupe ; sélection multiple dans la liste
  (Ctrl+clic, Maj+clic) pour changer groupe, couleur ou visibilité, ou supprimer en une fois.
- Préréglages d'échelle nommés, et option « garder l'échelle pour l'image suivante ».
- Dupliquer (Ctrl+D, clic droit sur une ligne, bouton de la sélection multiple), tout sélectionner
  (Ctrl+A), déplacer au clavier (flèches : un pixel, Maj : dix ; seulement la poignée cliquée en
  dernier s'il y en a une) ; chaque geste s'annule en un pas.
- Couleur libre à côté de la palette, pour une mesure ou toute la sélection.

**Caméra**
- Toutes les mesures fonctionnent sur le flux en direct ; pause, réticule gradué, capture qui garde
  l'échelle et les mesures. Les mesures suivent un changement de résolution.
- Réglages de la caméra (bouton Réglages) : seulement ceux que la caméra propose, appliqués en
  direct, retenus pour chaque caméra (même deux caméras du même modèle) et réappliqués à l'ouverture
  du flux ; « Valeurs par défaut » revient aux valeurs d'usine.
  - Linux : exposition, gain, mise au point et balance des blancs en automatique ou en manuel,
    netteté, luminosité, contraste, saturation… tout ce que le pilote expose.
  - Windows : mêmes réglages, mais un réglage que la caméra tient en automatique est affiché grisé
    (la bascule automatique/manuel n'est pas disponible) ; non essayé sur une vraie caméra.
  - macOS : pas de réglages de caméra.

**Fichiers et exports**
- Coller une image ou un fichier avec Ctrl+V ; copier l'image annotée dans le presse-papiers.
- Ajouter une image, ouvrir un projet ou démarrer un nouveau travail s'annule avec Ctrl+Z, sans
  boîte de confirmation.
- Exports SVG (image intégrée ou liée) et rapport PDF (image, échelle, tableau, statistiques).
- Fichiers récents, dernier dossier, unité, nombre de décimales et taille de la fenêtre retenus
  d'un lancement à l'autre, comme les derniers réglages du profil d'intensité. Toutes les
  préférences sont désormais dans un seul fichier `settings.json` ; les fichiers `language` et
  `camera` de la version 1.1.0 y sont repris au premier lancement.
- Fermer la fenêtre ne perd rien, sans boîte de confirmation : le travail en cours (série, mesures,
  échelles, captures et collages) est sauvegardé à la fermeture et toutes les quelques secondes,
  puis repris au lancement suivant, quel que soit le temps écoulé, toujours marqué « non
  enregistré » s'il l'était. Lancer avec un fichier ouvre ce fichier ; la session reste proposée
  dans le menu Ouvrir (« Sessions précédentes »), comme un travail non enregistré que l'on a
  remplacé (une image collée ou capturée compte, même sans mesure). Une session proposée dans ce
  menu et laissée là est supprimée 30 jours après y avoir été affichée pour la première fois ;
  jamais avant d'avoir été vue. Une sauvegarde impossible est signalée dans la barre d'état.
- Fenêtre des raccourcis clavier (F1) et « À propos » (version, licence, dépôt, lien de soutien
  Ko-fi), par le bouton « ? » de la barre d'état.

### Corrections

- Quarts de tour et miroirs s'annulent avec le reste : image, mesures et angle reviennent ensemble.
- Les exports (PNG, copie, images d'une série, SVG, PDF) montrent la photo redressée et corrigée
  de la perspective comme à l'écran.
- Redressement calculé hors de l'interface, avec une mémoire bornée.
- La distance point-droite et l'écart entre parallèles ne donnent plus de valeur quand les deux
  points de la droite sont confondus.
- Le panneau des mesures ne s'élargit plus sans fin quand une mesure est sélectionnée.
- La détection ne fait plus fermer l'application quand sa zone devient vide.
- Un fichier de préréglages ou de réglages partiellement abîmé ne fait plus perdre le reste.
- L'enregistrement d'une série n'écrase jamais une photo existante.
- Une image à perspective corrigée garde son échelle propre au lieu de la partager avec la série.
- « Garder l'échelle pour l'image suivante » vaut pour toutes les façons d'ouvrir une image.
- Tous les dialogues de fichiers partent du dernier dossier utilisé ; les images ajoutées entrent
  dans les fichiers récents.
- Caméra : Détecter et Profil, réservés aux images fixes, sont désactivés sur le flux ; Ctrl+Z
  après une capture ou un changement de résolution fait ce qu'on attend.
- Luminosité et contraste ne s'appliquent plus à toutes les images d'un export de série ni ne se
  perdent en ouvrant une image : ils appartiennent désormais à chaque image.
- Dans une série, une rafale de flèches, un réglage continu de couleur ou un glisser de curseur ne
  compte plus que pour une étape : Ctrl+Z défait de nouveau les étapes dans l'ordre où elles ont
  été faites, et les longues rafales n'effacent plus les étapes plus anciennes.
- Détection : les marges transparentes d'une image corrigée de la perspective ou recadrée de biais
  comptent comme fond (hors du seuil automatique), au lieu de passer pour du noir collé au bord.

Les projets enregistrés par les versions précédentes s'ouvrent toujours. Un projet utilise la
version 2 du format, que les versions 1.1 et antérieures refusent, dès que celles-ci le liraient de
travers : plusieurs images, correction de perspective, recadrage, réglage d'affichage,
redressement, rectangle incliné, groupe, barre d'échelle réglée ou mesure d'un type nouveau.

## 1.1.0 — 2026-11-24

- Interface en 10 langues (anglais, français, allemand, espagnol, italien, polonais, portugais du
  Brésil, japonais, coréen, chinois simplifié), installeur Windows dans les mêmes langues.
- Linux : entrée de menu, icônes, type de fichier `.meteroscope`, paquets `.deb` et `tar.gz`.

## 1.0.0 — 2026-11-24

Première version : ouvrir une photo ou capturer depuis une caméra, définir l'échelle, mesurer
longueurs, chemins, angles, surfaces, rectangles, cercles et compter des marqueurs, avec
statistiques ; projet `.meteroscope`, export CSV et image annotée ; installeur Windows.
