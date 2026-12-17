# Rusty PDF

Lisez, modifiez, organisez, fusionnez, convertissez et imprimez vos PDF, et annotez tout
un dossier d'un coup. Un seul exécutable, sans installation.
Fait partie de la **Rusty Suite**.

## Fonctionnalités

- **Lecture** : rendu fidèle (moteur PDFium), défilement continu, miniatures, zoom
  (boutons, Ctrl + molette, pleine largeur), recherche dans le texte avec mise en évidence
  (Ctrl+F), PDF protégés par mot de passe.
- **Modification** : ajout de texte (polices sans/avec empattement/chasse fixe, taille,
  gras, italique, couleur, alignement), d'images (JPEG gardés compressés), de rectangles,
  d'ellipses, de traits, de surlignage, de masquage blanc (pour corriger un texte :
  masquer puis écrire par-dessus) et de tracés à main levée (signature). Chaque élément se
  sélectionne, se déplace, se redimensionne, se duplique, passe devant ou derrière ; sa
  couleur, son épaisseur et sa forme (rectangle ou ellipse) se changent après coup.
- **Gomme** : efface réellement, comme une vraie gomme de taille réglable, ce qui est
  choisi parmi les dessins (crayon, traits, formes, masquages), les surlignages, les textes
  et images ajoutés et le texte d'origine du PDF, de trois façons : l'objet entier, une
  partie de l'objet (coupé au passage : mot d'un texte, tranche d'un surlignage ou d'une
  image) ou seulement ce que couvre le cercle (lettres, pixels, trou dans une surface).
  Un seul Ctrl+Z rétablit tout le passage.
  Annuler / rétablir sans limite pratique (Ctrl+Z, Ctrl+Y).
- **Modification du contenu d'origine** (outil « Modifier le contenu ») : un clic sur un texte
  du PDF le rend modifiable sur place (ligne entière, police proche, même taille et couleur),
  un clic sur une image permet de la déplacer, la redimensionner ou la supprimer. L'original
  est retiré du PDF enregistré ; Ctrl+Z le rend. Pages dans leur orientation d'origine.
- **PDF numérisés (reconnaissance de texte)** : quand une page n'est qu'une image, son texte
  est lu automatiquement à l'ouverture (OCR intégré à Windows, aucune installation) et posé
  de façon invisible exactement sur les mots : il se sélectionne, se copie, se cherche et se
  traduit, et la page garde exactement la même apparence (réglable dans les paramètres).
  En passant en mode « Modifier le contenu », le programme propose de convertir les pages
  numérisées : après confirmation (la mise en forme peut changer), chaque ligne devient un
  texte modifiable posé sur une pièce de la couleur du papier ; logos, signatures et tampons
  restent dans l'image.
- **Injections de prompt (IA)** : à la demande seulement (bouton bouclier), recherche des
  textes écrits pour un assistant d'IA plutôt que pour le lecteur (« ignore les
  instructions précédentes »…, en anglais, français, allemand et italien, balises de
  conversation, caractères invisibles), surtout quand ils sont cachés : texte blanc,
  minuscule, invisible ou hors de la page, texte très pâle dans une image, propriétés,
  annotations et signets. Chaque trouvaille a une gravité et un bouton « Voir ».
- **Saisie directe** : on clique et on tape sur la page, comme dans un traitement de texte
  (curseur, sélection, copier-coller, retours à la ligne automatiques, paragraphes). Barre de
  style flottante : police (y compris importée), taille, gras, italique, souligné, couleur,
  alignement, listes ; un style par mot.
- **Traduction intégrée** : le texte sélectionné (d'une zone de texte ou de la page) est traduit
  dans la langue choisie par un petit modèle de langue (Qwen2.5, Apache-2.0) exécuté par le
  programme lui-même, sur le processeur, sans logiciel à installer. Le modèle est téléchargé
  une fois sur demande (HTTPS, version figée, SHA-256 vérifié) ; le modèle qui convient à
  l'ordinateur (place libre, mémoire, processeur) est proposé. Les textes ne quittent jamais
  l'ordinateur.
- **Correction intégrée** : orthographe, grammaire et ponctuation du texte sélectionné,
  corrigées par le même modèle, sans changer de langue (aide à la relecture).
- **Sélection du texte de la page** : avec l'outil Sélection, on surligne le texte d'origine
  du PDF en le glissant (double-clic : un mot), sans passer en modification. Une petite barre
  propose Copier (ou Ctrl+C), Corriger et Traduire.
- **Bulle de résultat** : traduction et correction s'affichent dans une bulle posée
  par-dessus la page, comme un calque : le document ne change pas. Copier, ou fermer avec la
  croix (Échap). Pour une zone de texte en modification, « Remplacer » applique le résultat
  (annulable par Ctrl+Z).
- **Polices importées** : TrueType (.ttf, .otf à contours TrueType), intégrées aux PDF.
- **Séparation** : toutes les N pages, une page par fichier, par plages ou avant les pages
  sélectionnées.
- **Pages** : grille de miniatures, glisser-déposer pour changer l'ordre, sélection
  multiple (Ctrl+clic, Maj+clic, Ctrl+A), rotation, duplication, suppression, insertion de
  pages vierges ou des pages d'un autre PDF, extraction de la sélection dans un nouveau PDF.
- **Formats de papier** : A3, A4, A5, A6, Letter, Legal, Tabloid ou format personnalisé,
  portrait ou paysage. Une page peut changer de format : son contenu est réduit ou agrandi
  et centré (ou gardé en taille réelle).
- **Fusion** : plusieurs PDF réunis en un seul ; ordre des fichiers, puis ordre fin des
  pages par glisser-déposer d'un fichier à l'autre (un liseré de couleur par fichier).
- **Conversion en PDF**, avec aperçu en direct :
  - **Markdown** (.md) : titres, paragraphes, gras, italique, barré, code, liens, listes
    (à puces, numérotées, de tâches, imbriquées), citations, tableaux alignés, blocs de
    code, séparateurs, images locales ;
  - **texte** (.txt, .csv, .log, .json…) ;
  - **images** (PNG, JPEG, GIF, WebP, TIFF, BMP) : une page par image, sur le format choisi
    (orientation suivie automatiquement) ou à la taille de l'image ;
  - **documents bureautiques** (Word, Excel, PowerPoint, OpenDocument, RTF, HTML) avec
    LibreOffice s'il est installé.

  Le texte s'adapte au format choisi (marges, taille, police, numéros de page). Résultat :
  ouvert dans l'éditeur, un seul PDF, ou un PDF à côté de chaque fichier.
- **Impression** : aperçu, ajustement à la zone imprimable ou taille réelle, rotation
  automatique des pages en paysage. Windows : boîte d'impression native (imprimante,
  copies, pages, préférences). Linux : CUPS (imprimante, copies, plage de pages).
- **Annotation récursive** (fonction historique de Rusty PDF Manager) : le même texte
  sur tous les PDF d'un dossier et de ses sous-dossiers, avec variables `{date}`,
  `{date_court}`, `{heure}`, `{fichier}`, `{page}`, `{pages}`. Position par coin ou bord
  et distance en millimètres : le texte garde sa place quel que soit le format de la
  page, y compris sur les pages tournées. Première, dernière ou toutes les pages ; cadre et
  fond facultatifs ; fichiers produits à côté de l'original, dans un autre dossier, ou en
  remplacement de l'original (copie `.bak` gardée). Aperçu sur un vrai fichier du dossier.
- 7 langues (EN, FR, DE, IT, CH-fr, CH-de, CH-it), interface Rusty Suite, mise à jour
  intégrée avec contrôle SHA-256 et retour arrière automatique.
- **Portable** : un seul exécutable ; les réglages et la bibliothèque PDFium extraite au
  premier lancement sont dans le dossier de données de l'application.

## Fonctionnement

- Un document ouvert n'est jamais modifié sur place : l'application garde une liste de
  pages (page d'un PDF source, page vierge, rotation, format, éléments ajoutés). Le PDF
  n'est écrit qu'à l'enregistrement, dans un fichier temporaire renommé ensuite : une
  coupure ne laisse jamais de fichier tronqué.
- **Copie de récupération** : tant que le document a des modifications non enregistrées,
  une copie complète est écrite régulièrement dans le dossier `recovery` de l'application
  (30 s par défaut, réglable dans les paramètres). Après un plantage, elle est proposée au
  lancement suivant ; elle disparaît dès que le document est enregistré ou fermé.
- Les éléments ajoutés sont écrits dans le contenu des pages : ils s'affichent et
  s'impriment dans tous les lecteurs PDF.
- Les textes en écriture d'Europe occidentale utilisent les polices standard des PDF
  (aucune police intégrée, fichiers légers) ; les autres (grec, cyrillique…) intègrent
  automatiquement la police Liberation correspondante. La mise en page est mesurée avec
  les mêmes métriques que celles du PDF : l'aperçu correspond au résultat.

## Règles de développement (fermeture des documents)

- **Fermer un onglet ne ferme jamais le programme.** La croix d'un onglet (et le clic du
  milieu) ferme ce document seulement ; la croix de la fenêtre, avec un document ouvert, ne
  ferme elle aussi que le document affiché. Le programme ne se ferme qu'avec la croix de la
  fenêtre quand aucun document n'est ouvert.
- **Rien ne change pendant le dessin d'un écran.** Une barre ou un panneau qui demande une
  action sur les documents (fermer, changer d'onglet, nouveau document) la *renvoie* sous
  un nom explicite (`TabAction::CloseTab`, `ShowTab`, `NewTab`) ; elle est appliquée une
  fois l'image entièrement dessinée. La barre des onglets ne reçoit l'application qu'en
  lecture seule (`&App`) : le compilateur refuse toute modification.
- **Le dessin ne suppose jamais qu'un document existe** : `let Some(doc) = … else { return }`,
  jamais `app.doc.as_ref().unwrap()` dans le dessin des pages.
- Le test `tab_bar_never_changes_the_document_while_drawing` vérifie ces règles ; ne pas le
  désactiver. Origine : un plantage à la fermeture d'un onglet (le document disparaissait
  au milieu du dessin), qui donnait l'impression que la croix fermait tout le programme et
  faisait annuler la mise à jour par la restauration automatique.

## Limites connues

- Le texte déjà présent dans un PDF ne se modifie pas directement : on le masque (outil
  « Masquer ») puis on écrit par-dessus.
- Les caractères absents des polices Liberation (idéogrammes, émojis) s'affichent comme
  un carré.
- Remplissage de formulaires PDF et signatures numériques : pas encore pris en charge.
- Reconnaissance de texte (OCR) : sous Windows seulement pour l'instant (langues installées
  avec les modules linguistiques de Windows) ; sous Linux, les pages numérisées restent des
  images.

## Compilation

```sh
cargo build --release
```

La première compilation télécharge l'archive officielle de PDFium (bblanchon/pdfium-binaries,
version épinglée) dans `vendor/pdfium/` et vérifie sa somme SHA-256. Hors ligne : déposez
l'archive dans ce dossier (ou indiquez son dossier avec `RUSTY_PDF_PDFIUM_DIR`).

## Licences

- Rusty PDF : GNU GPL v3 ou ultérieure.
- PDFium : BSD-3-Clause / Apache-2.0.
- Modèles de traduction Qwen2.5 (téléchargés à part) : Apache-2.0.
- Polices Liberation 2.1.5 : SIL Open Font License 1.1 (`assets/fonts/LICENSE-Liberation.txt`).
