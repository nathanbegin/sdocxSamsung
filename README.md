# Samsung Notes → PDF vectoriel

Convertit les notes Samsung Notes (`.sdocx`) en PDF **vectoriel** (traits nets à tout niveau de zoom).

- **Application Windows (interface graphique)**: entrée à gauche, sortie et rapport à droite
  (avertissements et erreurs inclus). Télécharge `SamsungNotes2PDF.exe` dans l'onglet
  *Actions* (artefact du dernier build) ou *Releases* (quand un tag `vX.Y.Z` est poussé), puis double-clique.
- **Ligne de commande**: `SamsungNotes2PDF.exe note.sdocx sortie.pdf` (voir `--help`).
- **Version web locale** dans `web/` (`python3 web/app.py`, nécessite le binaire compilé).

Dans Samsung Notes: menu ⋮ → *Enregistrer/Partager la note en fichier Samsung Notes* pour obtenir le `.sdocx`.

## Compiler
```bash
cargo build --release   # binaire: target/release/sdocx2pdf(.exe)
```

## Crédits
Le moteur de conversion (`sdocx/`, `sdocx2pdf/` hors `gui.rs`) vient de
[squ1dd13/sdocx2pdf](https://github.com/squ1dd13/sdocx2pdf) (licence MIT, voir `LICENSE`).
L'interface graphique (`sdocx2pdf/src/gui.rs`) et la version web sont des ajouts.
