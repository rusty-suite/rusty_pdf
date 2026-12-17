# Changelog

Toutes les modifications notables de ce projet sont documentées ici.

Le format suit [Keep a Changelog](https://keepachangelog.com/fr/1.1.0/)
et le projet respecte le [Versionnage sémantique](https://semver.org/lang/fr/) :
`MAJEUR.MINEUR.CORRECTIF`, tags Git `vX.Y.Z` identiques à la version de `Cargo.toml`.

## [Non publié]

## [0.19.1] - 2026-12-17

### Corrigé
- La croix d'un onglet de document faisait planter le programme (il se fermait entièrement, et la mise à jour était ensuite annulée par la restauration automatique). Le document était fermé au milieu du dessin de l'écran ; la fermeture se fait maintenant une fois l'écran dessiné, l'écran des pages ne suppose plus qu'un document existe, et un test vérifie ces règles. L'info-bulle précise que le programme reste ouvert.

## [0.19.0] - 2026-12-16

### Ajouté
- Gomme : trois façons d'effacer, au choix dans ses réglages. « L'objet entier » : tout élément touché disparaît. « Une partie de l'objet » (par défaut) : l'élément est coupé au passage et seule la partie touchée part (trait ou contour coupé, mot retiré d'un texte, tranche d'un surlignage, d'un masquage, d'un rectangle plein ou d'une image). « Seulement sous le cercle » : seul ce que couvre le cercle part (lettres d'un texte, pixels d'une image, trou dans un surlignage ou une forme pleine). Le texte d'origine du PDF suit aussi ces modes : la ligne touchée devient une zone de texte d'où le mot ou les lettres sont retirés. Les retouches d'images se font en relâchant ; une trace montre d'ici là ce qui sera retiré.

## [0.18.0] - 2026-12-15

### Ajouté
- Outil « Gomme » : efface réellement ce qu'il touche, avec une taille réglable et un rond qui montre sa trace. On choisit ce qu'il efface : dessins (crayon, traits, formes, masquages), surlignages, textes et images ajoutés, texte d'origine du PDF (décoché par défaut). Un trait de crayon est coupé là où passe la gomme (les morceaux restent des éléments séparés), un surlignage est coupé en deux, une forme, un trait ou un texte ajouté touchés disparaissent. Un seul Ctrl+Z rétablit tout un passage.
- Rectangle ou ellipse : la forme d'un élément dessiné se change après coup dans le panneau des propriétés.
- PDF numérisés : le texte des pages qui ne sont qu'une image est reconnu à l'ouverture (OCR intégré à Windows, aucun programme lancé) et posé de façon invisible sur les mots. Il se sélectionne, se copie, se cherche et se traduit, sans que la page change d'apparence. Réglage « Reconnaître le texte des PDF numérisés » dans les paramètres (activé par défaut).
- Mode « Modifier le contenu » sur un document numérisé : après un avertissement (la mise en forme peut changer), chaque ligne devient un texte modifiable posé sur une pièce de la couleur du papier ; logos, signatures et tampons restent dans l'image.
- Outil « Injections de prompt » (bouclier, jamais lancé de lui-même) : cherche les textes écrits pour une IA plutôt que pour le lecteur, en quatre langues, y compris cachés (blanc, minuscule, invisible, hors de la page, très pâle dans une image, propriétés, annotations, signets), avec une gravité et un bouton « Voir » pour chaque trouvaille.

### Modifié
- L'outil « Masquer » (peinture blanche par-dessus) a une nouvelle icône, et son stylo s'appelle « Stylo blanc » pour ne pas le confondre avec la gomme.
- Le bouton « Fermer le document » a sa propre icône (document barré) et n'est plus dans le coin droit de la barre, juste sous la croix de la fenêtre qui quitte le programme.

## [0.17.0] - 2026-12-14

### Ajouté
- Sélection de texte : deux poignées (début et fin) permettent d'ajuster la sélection après coup ; le curseur change au survol d'une poignée et un simple clic dessus ne retire pas la sélection.

### Corrigé
- Fermer le dernier document ne ferme plus le programme : une nouvelle demande de fermeture juste après (même geste répété) est ignorée, et le programme reste ouvert tant qu'un document s'ouvre, s'enregistre ou qu'une question attend une réponse. Chaque décision est notée dans le journal.

### Modifié
- Kit Rusty Suite v0.25.1 : plus aucun programme système lancé (ouverture de dossier par l'API de Windows, mode service sans PowerShell).

## [0.16.2] - 2026-12-14

### Corrigé
- Le programme ne lance plus PowerShell ni `tasklist`, deux lancements qui faisaient réagir les antivirus. Sous Windows, la signature numérique est lue par l'API du système (kit v0.24.1, WinVerifyTrust), à l'ouverture et avant chaque mise à jour, et la recherche des copies de récupération vérifie si une fenêtre est encore ouverte par l'API, elle aussi.

### Modifié
- Kit Rusty Suite mis à jour en v0.24.1 (il était en v0.14.0).


## [0.16.1] - 2026-12-13

### Corrigé
- Traduction vers d'autres langues que l'anglais et le français : la langue choisie est maintenant donnée au modèle par son nom anglais et son nom local (« Japanese (日本語) »), et chaque traduction est une requête neuve dans cette langue. Pour les langues à écriture propre (russe, ukrainien, grec, arabe, hébreu, hindi, chinois, japonais, coréen), un résultat resté en grande partie dans une autre écriture est redemandé une fois. La consigne a aussi été simplifiée : le modèle ne recopie plus des phrases entières en anglais.
- Les listes de langues et les autres menus s'affichent toujours devant la barre de sélection, la bulle de traduction et la barre de texte. Un clic dans un menu ne sélectionne plus le texte de la page situé derrière.


## [0.16.0] - 2026-12-13

### Ajouté
- **Sélection du texte de la page sans passer en modification** : avec l'outil Sélection, glisser sur le texte d'origine du PDF le surligne (curseur « I » au-dessus du texte, double-clic pour un mot). Une petite barre au-dessus de la sélection propose Copier (aussi Ctrl+C), Corriger et Traduire. Fonctionne sur les pages sans rotation ni changement de format, comme la recherche.
- **Bulle de traduction et de correction** : le résultat s'affiche dans une bulle posée par-dessus la page, comme un calque, avec l'avancement pendant le calcul. Le document n'est pas modifié : on copie le résultat ou on ferme la bulle (croix ou Échap).

### Modifié
- En modification d'une zone de texte, la traduction et la correction ne remplacent plus le texte directement : la bulle montre d'abord le résultat, « Remplacer » l'applique (une étape d'annulation) et la croix l'écarte.

### Corrigé
- Mode modification : sur certains PDF (titre écrit lettre par lettre, par exemple « TEST A colleague leaving – 10.12.2026 »), une ligne était coupée en morceaux. Le texte modifié se superposait alors à l'original encore visible, et le texte lu était incomplet (« TE T A co ea e ea »). Les lettres d'une même ligne sont maintenant regroupées d'après leur position verticale.
- Traduction et correction : un titre court ou un fragment illisible ne fait plus écrire au modèle une réponse du type « Je ne comprends pas ce que vous demandez » dans le document. Le texte est transmis comme une donnée, et une réponse qui ne ressemble pas à un résultat laisse la ligne inchangée.

## [0.15.0] - 2026-12-12

### Ajouté
- **Correction de l'orthographe et de la grammaire** : bouton « Corriger » (Aa) à côté de « Traduire » dans la barre de texte. Il corrige la sélection (ou toute la zone de texte choisie) avec le même modèle intégré, sans changer de langue. Le traitement se fait paragraphe par paragraphe, avec l'avancement affiché et un bouton Arrêter. Le texte corrigé remplace l'original en une étape d'annulation, et « Aucune faute trouvée » s'affiche si rien ne change. C'est une aide à la relecture : le modèle 1.5B corrige bien les fautes courantes mais peut en laisser passer ou reformuler légèrement.

## [0.14.0] - 2026-12-12

### Ajouté
- **Traduction intégrée du texte sélectionné** : bouton « Traduire » dans la barre de texte. Il traduit la sélection (ou toute la zone de texte choisie) dans la langue voulue : liste de 20 langues ou n'importe quelle autre saisie à la main, dernière langue en tête. La traduction se fait paragraphe par paragraphe (mise en page gardée, avancement affiché, bouton Arrêter) et remplace l'original en une étape d'annulation. Si la zone a changé pendant le calcul, rien n'est écrasé et la traduction est copiée dans le presse-papiers.
- Moteur intégré au programme : un petit modèle de langue (Qwen2.5 0.5B, 675 Mo, rapide mais approximatif ; ou 1.5B, 1,1 Go, bien plus fidèle et presque aussi rapide sur un processeur récent ; Apache-2.0) tourne sur le processeur, sans logiciel à installer. L'exécutable reste léger : le modèle est téléchargé une seule fois, sur demande, dans le dossier de données du programme.
- Choix du modèle au téléchargement : l'espace disque libre, la mémoire et le nombre de cœurs du processeur sont lus, le modèle qui convient est présélectionné, et un modèle qui ne tient pas sur le disque est grisé.
- Sécurité : téléchargement en HTTPS depuis une version figée du dépôt, taille et somme SHA-256 vérifiées (fichier refusé et effacé sinon), nouvelle vérification avant chaque chargement. Les textes traduits ne quittent jamais l'ordinateur.
- Paramètres › Traduction : modèles téléchargés, modèle en service, changer de modèle, retirer un modèle.

## [0.13.0] - 2026-12-10

### Ajouté
- Pages : nouveau mode « Remettre en page le texte » dans l'ajustement au format. Une page paysage peut passer en portrait (et inversement) : le texte est recomposé à la largeur de la nouvelle page au lieu d'être réduit. Les titres, paragraphes, listes à puces et images sont conservés. Les pages sans texte, ou avec annotations ou éléments masqués, restent inchangées et un message le signale.

## [0.12.1] - 2026-12-04

### Modifié
- Kit Rusty Suite v0.14.0 : la mise à jour automatique sous Linux installe le paquet .deb publié (le binaire brut n'est plus publié).

### Corrigé
- Linux : le logo du programme s'affiche dans le dock et la barre des tâches (identifiant d'application = lanceur du paquet .deb).

## [0.12.0] - 2026-12-04

### Ajouté
- Miniatures de gauche : **glisser-déposer** pour changer l'ordre des pages (trait d'insertion, défilement automatique près des bords) et **menu du clic droit** : dupliquer, supprimer, insérer une page vierge au-dessus ou en dessous, pivoter.
- Gomme (« Masquer ») : choix de la **forme** : rectangle, **rond**, **stylo effaceur** à main levée (épaisseur réglable) ou **texte ou image** : un clic sur une ligne de texte ou une image d'origine la retire du fichier, pas seulement cachée.

### Corrigé
- « Modifier le contenu » sur les PDF produits par des outils (rapports, navigateurs…) : le contenu rangé dans des formulaires (XObject) imbriqués n'était pas sélectionnable ; il est maintenant trouvé à sa place, modifiable et retiré à l'enregistrement (le formulaire concerné est mis à plat, même apparence).
- Texte dont la police n'a pas de correspondance Unicode : il est sélectionnable aussi (la zone de remplacement s'ouvre vide, à retaper).

## [0.11.0] - 2026-12-02

### Ajouté
- Annotation récursive : trois sources au choix, en vignettes : **fichiers** choisis un par un (boîte de dialogue ou glisser-déposer, où qu'ils soient), **dossier** (sans ses sous-dossiers) ou **arborescence** (dossier et tous ses sous-dossiers).
- Touche F1 : appui court, fenêtre des raccourcis clavier ; F1 maintenue, le bouton survolé affiche son raccourci.
- Paramètres, À propos : signature numérique du programme (sceau officiel de Rusty Suite) et bouton « Exporter le journal » (dossier personnel et nom du compte masqués).

### Modifié
- Annotation récursive : écran refait selon la charte, en cartes (sources, texte, position, sortie), variables en pastilles au libellé clair, actions alignées à droite, presque plus de texte libre.
- Kit de la suite v0.9.0 : une mise à jour non signée par Rusty Suite est refusée.

### Corrigé
- Le bouton de fermeture de la fenêtre (ou Alt+F4) ne ferme plus tout le programme quand un document est ouvert : il ferme ce document (question s'il a des modifications) et le programme reste ouvert, même pour le dernier document.

## [0.10.1] - 2026-12-01

### Modifié
- « Modifier le contenu » devient un mode : l'outil reste actif après chaque modification et se quitte d'un nouveau clic sur son bouton. Pendant ce mode, un texte déjà modifié se réécrit d'un clic, un élément se déplace ou se redimensionne directement.

### Corrigé
- Annotation récursive et conversion : la colonne d'options n'est plus coupée à droite (distances, choix des pages, textes d'aide). Elle est plus large, réglable à la souris, et sa barre de défilement ne recouvre plus les champs ; les distances sont placées sous la grille de position.

## [0.10.0] - 2026-12-01

### Ajouté
- Modifier un document ouvert : outil « Modifier le contenu ». Au survol, le texte (ligne entière) ou l'image d'origine du PDF est encadré ; un clic rend le texte modifiable sur place (police proche, même taille et couleur) ou l'image déplaçable, redimensionnable et supprimable. L'objet d'origine est retiré du PDF enregistré, la source n'est jamais modifiée ; Ctrl+Z rend l'original.

## [0.9.0] - 2026-12-01

### Ajouté
- Onglets de documents, comme dans un navigateur : chaque PDF ouvert (boîte « Ouvrir »,
  explorateur, glisser-déposer, fusion, conversion, document vierge) s'ouvre dans un nouvel
  onglet au lieu de remplacer le document en cours. Un clic affiche un document (sa vue et
  sa sélection de pages sont gardées), × ou clic du milieu ferme l'onglet, + ouvre un
  document vierge ; un point signale les modifications non enregistrées.

### Modifié
- Quitter avec plusieurs documents modifiés : chaque onglet concerné est affiché puis la
  question « enregistrer ? » est posée pour lui.
- Les PDF ouverts depuis l'explorateur vont dans un onglet de la fenêtre ouverte (le bouton
  « Nouvelle fenêtre » reste disponible).

## [0.8.0] - 2026-11-30

### Ajouté
- Plusieurs documents ouverts en même temps, chacun dans sa fenêtre : un PDF ouvert depuis
  l'explorateur (double-clic, « Ouvrir avec ») alors qu'un document est déjà ouvert s'ouvre
  dans une nouvelle fenêtre au lieu de le remplacer. Bouton « Nouvelle fenêtre » et
  Ctrl+Maj+N.

### Corrigé
- Copies de récupération : celle d'un document ouvert dans une autre fenêtre n'est plus
  proposée comme si elle était orpheline.
- Deux fenêtres lancées en même temps au premier démarrage : extraction de PDFium sûre.

## [0.7.1] - 2026-11-30

### Ajouté
- Éditeur, panneau de la page : format de papier de la page affichée (format, orientation,
  ajustement du contenu), « Appliquer à toutes les pages » et « Taille d'origine ». Réglages
  partagés avec la section Pages.

## [0.7.0] - 2026-11-30

### Corrigé
- « Définir par défaut » ouvrait un dossier au lieu de la page « Applications par défaut » de Windows (kit rusty_kit v0.7.2).

### Ajouté
- Compression réglable de chaque image (panneau des propriétés) : résolution à la taille
  imprimée (72, 96, 150, 200, 300 ppp ou valeur libre de 36 à 1200) et qualité JPEG (30 à
  95 %). Taille du fichier d'origine et taille estimée dans le PDF, calculée en arrière-plan.
- « Appliquer à toutes les images » : même réglage de qualité pour toutes les images du
  document, en une étape d'annulation.
- Paramètres : qualité des images ajoutées (originale ou compressée, résolution, qualité
  JPEG), appliquée à chaque nouvelle image.

### Corrigé
- La question « lecteur PDF par défaut » revenait à chaque lancement : elle n'est plus
  posée si Rusty PDF est déjà le lecteur par défaut (détection Windows 11 récent corrigée,
  kit rusty_kit v0.7.1), ni après « Oui » ou « Ne plus demander » ; « Plus tard » la
  repousse de 30 jours.
- Très grandes images refusées (« Memory limit exceeded ») : la limite de mémoire du
  décodeur est retirée, l'image est gardée en pleine résolution.
- Plusieurs grandes images (photos de 30 Mo et plus) : la mémoire n'est plus saturée.
  Seuls le fichier d'origine et un aperçu réduit (2048 px) sont gardés ; l'image complète
  est décodée à l'enregistrement, une à la fois, et le PDF garde la pleine résolution.
  L'aperçu reste sous la taille de texture des cartes graphiques.

## [0.6.0] - 2026-11-30

### Ajouté
- Glisser-déposer d'images sur la page en cours d'édition : la page visée s'encadre
  pendant le survol, l'image est posée au point de dépôt puis sélectionnée (déplacer,
  redimensionner). Plusieurs images à la fois, en cascade, une seule étape d'annulation.
- Outil Image : sélection de plusieurs images en une fois.
- Qualité de chaque image dans le PDF (panneau des propriétés) : originale (par défaut,
  image gardée intacte) ou compressée (200 ppp à la taille imprimée, JPEG 85 % ; une image
  transparente reste sans perte). Résolution effective affichée, avertissement si elle est
  faible.

### Modifié
- Une image est posée à sa taille naturelle, réduite seulement si elle dépasse la page
  (et non plus à la moitié de la page au maximum).

## [0.5.0] - 2026-11-30

### Ajouté
- Lecteur PDF par défaut : proposé au démarrage (Oui / Plus tard / Ne plus demander) et
  dans les paramètres ; sous Windows, la page « Applications par défaut » s'ouvre sur
  Rusty PDF pour confirmer.
- Clic droit dans l'explorateur (paramètres, section « Explorateur de fichiers ») :
  « Ouvrir avec Rusty PDF » sur les PDF et « Convertir en PDF » sur les fichiers pris en
  charge (Markdown, texte, images, documents bureautiques), PDF créé à côté de chaque fichier.
- Ligne de commande `--convert <fichiers>` ; plusieurs fichiers sélectionnés sont regroupés
  dans la fenêtre déjà ouverte.

### Modifié
- Recherche des mises à jour à chaque démarrage (et non plus une fois par jour).

## [0.4.1] - 2026-11-30

### Modifié
- Mise à jour : animation de travail pendant le téléchargement et l'installation, fenêtre maintenue ouverte (kit rusty_kit v0.6.0).

## [0.4.0] - 2026-11-30

### Ajouté
- Barre d'outils de l'éditeur : boutons « Ajouter une page vierge » (même format, après la page courante) et « Retirer cette page » (Ctrl+Z l'annule).

## [0.3.0] - 2026-11-30

### Ajouté
- Saisie directe du texte sur la page, comme dans un traitement de texte : clic avec l'outil Texte, curseur, sélection à la souris ou au clavier (Maj+flèches, double-clic sur un mot, Ctrl+A), copier / couper / coller, retours à la ligne automatiques à la marge, paragraphes (Entrée), annuler / rétablir pendant la saisie.
- Barre de style flottante au-dessus de la zone en cours de saisie (et dans le panneau des propriétés) : police, taille, gras, italique, souligné, couleur, alignement, listes à puces et numérotées ; le style s'applique à la sélection, mot par mot (Ctrl+B / Ctrl+I / Ctrl+U).
- Redimensionnement avec huit poignées (coins et milieux des côtés) ; images : proportions gardées par défaut, case « Garder les proportions » pour un mode libre, Maj inverse le mode pendant le glisser.
- Séparer un PDF : toutes les N pages, une page par fichier, par plages (« 1-3, 4-10, 11- ») ou avant chaque page sélectionnée ; aperçu des fichiers produits, dossier et nom de base, jamais d'écrasement d'un fichier existant.
- Import de polices TrueType (.ttf, .otf à contours TrueType) dans les paramètres : utilisables pour le texte, la conversion et l'annotation récursive, intégrées aux PDF ; gras / italique pris dans les fichiers de la même famille.

### Modifié
- Paramètres : contenu défilant (la fenêtre tient sur un petit écran).
- Mise en forme du code fixée par `rustfmt.toml`.

## [0.2.0] - 2026-11-30

### Ajouté
- Copie de récupération automatique : tant qu'un document a des modifications non enregistrées, une copie complète est gardée dans le dossier de l'application (toutes les 30 s par défaut, réglable de 10 s à 10 min, désactivable). Après un plantage ou une fermeture forcée, Rusty PDF propose de la récupérer au lancement suivant ; le fichier d'origine n'est écrit qu'à l'enregistrement.

### Corrigé
- Liste des fichiers récents : l'icône de fichier s'affichait comme un caractère parasite.

## [0.1.1] - 2026-11-30

### Corrigé
- Insertion d'image : la boîte de choix du fichier s'ouvre devant la fenêtre (elle pouvait apparaître derrière et donner l'impression d'un programme bloqué), et l'image est lue en arrière-plan (fichiers OneDrive téléchargés à la demande, grandes photos) sans figer la fenêtre. Toutes les boîtes de dialogue de fichiers sont désormais rattachées à la fenêtre.

## [0.1.0] - 2026-11-30

### Ajouté
- Nouvelle version complète de Rusty PDF, réécrite sur la charte Rusty Suite (remplace
  Rusty PDF Manager, Rusty PDF Concatener et Add Date to PDF).
- Lecteur : rendu PDFium, défilement continu, miniatures, zoom, recherche avec mise en
  évidence, PDF protégés par mot de passe.
- Éditeur : texte, image, rectangle, ellipse, trait, surlignage, masquage blanc, tracé à
  main levée ; sélection, déplacement, redimensionnement, ordre, duplication ; annuler /
  rétablir.
- Pages : réorganisation par glisser-déposer, sélection multiple, rotation, duplication,
  suppression, pages vierges, insertion d'un autre PDF, extraction, changement de format
  (A3 à A6, Letter, Legal, Tabloid, personnalisé ; ajusté ou taille réelle).
- Fusion de plusieurs PDF avec ordre des fichiers et des pages.
- Conversion en PDF avec aperçu en direct : Markdown, texte, images, documents
  bureautiques (LibreOffice) ; mise en page adaptée au format, marges, police, taille,
  numéros de page.
- Impression : aperçu, ajustement, rotation automatique ; boîte native sous Windows, CUPS
  sous Linux.
- Annotation récursive d'un dossier : texte à variables, position adaptée à chaque format
  (pages tournées comprises), pages visées, cadre, fond, trois modes de sortie (suffixe,
  autre dossier, remplacement avec copie de sécurité), aperçu sur un vrai fichier.
- 7 langues, mise à jour intégrée, exécutable portable (PDFium intégré et vérifié).
