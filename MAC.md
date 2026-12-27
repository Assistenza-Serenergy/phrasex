# Phrase X 0.4.5: prove sul Mac prima di pubblicare

Istruzioni per Claude Code sul Mac. Le novità dalla 0.4.3 alla 0.4.5 sono state scritte e provate sul PC Windows: sul Mac sono
passati solo i test automatici, nessuno le ha ancora usate con tasti e finestre veri. La 0.4.5 si pubblica dopo queste prove.
Parla in italiano, in breve. Leggi prima `HANDOFF.md`: valgono le sue regole.

## Regole
- Fai tu le prove, con lo schermo sbloccato e solo su documenti e frasi di prova. Le frasi vere non si modificano, non si cancellano
  e non si copiano nei risultati. Alla fine appunti, scorciatoie e impostazioni tornano com'erano.
- Annota tutte le prove, poi correggi. Ripeti solo quelle andate male: troppe prove danno fastidio.
- Password, permessi e portachiavi li conferma l'utente. Mai `scripts/mac-try.sh`, mai le prove sui Mac di GitHub.
- Se una cosa non la puoi provare da solo (per esempio il tasto Fn vero), chiedi all'utente di premere, una prova alla volta.

## 1. Installa la 0.4.5
1. `git pull` nella cartella del progetto. Questo file è nel commit della 0.4.5: le azioni «Mac» e «Windows» di quel commit devono
   essere finite bene (`gh run list --limit 4`).
2. Scarica l'app dall'azione «Mac»: `gh run download <numero> --name phrasex-mac`. Non usarne una compilata sul Mac: non ha la firma
   vera, quindi perderebbe il permesso e l'accesso Google.
3. Chiudi Phrase X, copia `~/Library/Application Support/PhraseX` sulla Scrivania, sostituisci l'app e aprila. È normale che il
   portachiavi chieda la password una volta.
4. In Impostazioni > Aggiornamenti la versione deve essere 0.4.5 e le abbreviazioni devono funzionare senza ridare il permesso.

## 2. Prove (per ognuna: OK, oppure cosa è successo)
**Scorciatoie con un solo tasto**
1. In Impostazioni > Generale registra per lo screenshot di un'area, una alla volta: Fn+S, Ctrl+S, Option+S, Cmd+S. Il campo mostra
   quella giusta, la scorciatoia parte da un'altra app e lì non arriva la lettera.
2. Tolta la scorciatoia (campo, poi Backspace) quei tasti tornano a fare quello che fanno di solito.
3. Si possono togliere anche quella della ricerca e, in Appunti, quella della cronologia: nessun messaggio «Scorciatoia non valida».

**Finestre affiancate**
4. L'elenco mostra tutte le finestre aperte: anche quella di Phrase X, quelle ridotte nel Dock, quelle a schermo intero e quelle delle
   app nascoste (Cmd+H). Restano fuori solo quelle su un'altra scrivania.
5. Affianca 2 finestre, poi 3, poi 4. Con 4: due sopra e due sotto, oppure quattro colonne (Tab cambia).
6. Mettine insieme una a schermo intero, una nascosta e una ridotta nel Dock. Ripremendo la scorciatoia tornano tutte com'erano.
7. Affianca anche la finestra di Phrase X: l'app non si blocca e non si chiude.

**Annulla (Cmd+Z) e rifai (Cmd+Maiusc+Z) nella finestra di Phrase X**
8. Crea la cartella «Prova Mac» con tre frasi. Sposta una frase in un'altra cartella di prova: Cmd+Z la riporta, Cmd+Maiusc+Z la risposta.
9. Sposta le tre frasi insieme: un solo Cmd+Z le riporta tutte. Lo stesso eliminandole.
10. Scrivi nel testo di una frase: Cmd+Z toglie prima il testo appena scritto, poi annulla la modifica precedente.
    Ripeti dopo aver inserito una data con il pulsante «Data».
11. Cambia la scorciatoia di una frase e premi Cmd+Z senza uscire dal campo: torna quella di prima e nel campo non compare Cmd+Z.
12. In Impostazioni cambia una scorciatoia, il tema e l'ordine, poi Cmd+Z tre volte: tornano com'erano.
13. Cmd+Z dal menu Modifica e con i tasti non deve annullare due cose alla volta.

**Quello che c'era già**
14. In TextEdit un'abbreviazione di prova si espande, anche scrivendo in fretta; la ricerca inserisce una frase.
15. Clic destro sull'icona di Phrase X nella barra in alto: esce il menu, anche con un'app a schermo intero.

Se l'app si chiude o si blocca:

    ls -t ~/Library/Logs/DiagnosticReports | grep -i phrasex
    log show --last 5m --style compact --predicate 'process == "phrasex-app" AND NOT subsystem BEGINSWITH "com.apple.WebKit"' | tail -200

## 3. Se qualcosa non va
1. Correggi il codice. La versione resta 0.4.5, perché non è ancora pubblicata. Passano `cargo test --workspace` e, in `app`,
   `node node_modules/typescript/bin/tsc --noEmit`.
2. Un solo commit con tutte le correzioni e push su `main`. Se hai imparato qualcosa di utile, aggiungilo a `HANDOFF.md`.
3. Aspetta le azioni «Mac» e «Windows» di quel commit, installa l'app nuova e ripeti le prove andate male.

## 4. Quando è tutto a posto
1. Cancella le frasi e i file di prova e la copia dei dati sulla Scrivania, rimetti le impostazioni com'erano.
2. Di' all'utente com'è andata, in poche righe, e chiedi se pubblicare. Non pubblicare senza il suo sì.
3. Con il suo sì, prima di qualsiasi altro push (la pubblicazione prende le app compilate per l'ultimo commit):

       gh workflow run release.yml -f notes="- Ctrl+Z (Cmd+Z su Mac) annulla ogni modifica fatta in Phrase X, anche alle scorciatoie e alle impostazioni. Ctrl+Y (Cmd+Maiusc+Z) la rifà.
       - Windows: scorciatoie con Fn + una lettera sui portatili MSI.
       - Le scorciatoie della ricerca e degli appunti si possono togliere."

4. Controlla che la release v0.4.5 abbia i file per Windows e per Mac e `latest.json`.
5. Togli questo file da GitHub: `git rm MAC.md`, in `HANDOFF.md` metti 0.4.5 come versione corrente, commit e push su `main`.
