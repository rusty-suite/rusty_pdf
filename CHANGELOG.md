# Changelog

Toutes les modifications notables de ce projet sont documentées ici.

Le format suit [Keep a Changelog](https://keepachangelog.com/fr/1.1.0/)
et le projet respecte le [Versionnage sémantique](https://semver.org/lang/fr/) :
`MAJEUR.MINEUR.CORRECTIF`, tags Git `vX.Y.Z` identiques à la version de `Cargo.toml`.

## [Non publié]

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
