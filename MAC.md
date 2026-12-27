# Phrase X 0.4.5: compilarla e provarla sul Mac prima di pubblicare

Istruzioni per Claude Code sul Mac. Le novità dalla 0.4.3 alla 0.4.5 sono state scritte e provate sul PC Windows: sul Mac sono
passati solo i test automatici, nessuno le ha ancora usate con tasti e finestre veri. La 0.4.5 si pubblica dopo queste prove.
Parla in italiano, in breve. Leggi prima `HANDOFF.md`: valgono le sue regole.

## Regole
- Fai tu le prove, con lo schermo sbloccato e solo su documenti e frasi di prova. Le frasi vere non si modificano, non si cancellano
  e non si copiano nei risultati. Alla fine appunti, scorciatoie e impostazioni tornano com'erano.
- Annota tutte le prove, poi correggi. Ripeti solo quelle andate male: troppe prove danno fastidio.
- Password, permessi e portachiavi li conferma l'utente. GitHub non compila e non prova più niente per Mac: si fa tutto qui.
- Se una cosa non la puoi provare da solo (per esempio il tasto Fn vero), chiedi all'utente di premere, una prova alla volta.

## 1. Compila e installa la 0.4.5 su questo Mac
L'utente vuole che Phrase X si possa compilare anche qui, e che GitHub non la compili più. Lo fa `sh scripts/mac-build.sh`.
1. `git pull` nella cartella del progetto. Se mancano Xcode command line tools, Rust o Node 24, installali come dice `HANDOFF.md`.
2. Prendi i tre file che servono per compilare: il certificato e i due file di Google. Sono su GitHub nella bozza di release
   «mac-keys», che vede solo l'account dell'utente. Dalla cartella del progetto:

       mkdir -p ~/.tauri && chmod 700 ~/.tauri
       gh release download mac-keys --repo Assistenza-Serenergy/phrasex --dir ~/.tauri --clobber
       chmod 600 ~/.tauri/phrasex-mac.p12 ~/.tauri/google-oauth.json ~/.tauri/firebase.json
       cp ~/.tauri/google-oauth.json ~/.tauri/firebase.json app/src-tauri/

   Restano sul Mac per sempre, in `~/.tauri` e in `app/src-tauri`: servono a ogni compilazione. Non mostrarne il contenuto, non metterli
   in un commit (il repo è pubblico) e non pubblicare quella bozza.
3. Lancia `sh scripts/mac-build.sh`. Se dice ancora che manca un file, controlla il passo 2. Non creare un certificato nuovo: macOS
   toglierebbe il permesso.
4. Quando ha compilato (l'ultima riga è «Built: ...») e i tre file sono in `~/.tauri`, toglili da GitHub:
   `gh release delete mac-keys --repo Assistenza-Serenergy/phrasex --yes`. Poi `gh release list` non deve più mostrare «mac-keys».
5. Alla prima firma macOS chiede la password del Mac: la scrive l'utente e sceglie «Consenti sempre».
6. Chiudi Phrase X, copia `~/Library/Application Support/PhraseX` sulla Scrivania, sostituisci l'app in Applicazioni con quella
   compilata (lo script ne scrive il percorso alla fine) e aprila. È normale che il portachiavi chieda la password una volta.
7. In Impostazioni > Aggiornamenti la versione deve essere 0.4.5, le abbreviazioni devono funzionare senza ridare il permesso e
   l'accesso Google deve essere ancora attivo.

Lo script è stato scritto sul PC Windows e non è mai stato lanciato su un Mac: se non va, correggilo.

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
2. Ricompila qui con `sh scripts/mac-build.sh`, installa e ripeti le prove andate male, finché vanno.
3. Un solo commit con tutte le correzioni e push su `main`. Se hai imparato qualcosa di utile, aggiungilo a `HANDOFF.md`.

## 4. Quando è tutto a posto
1. Cancella le frasi e i file di prova e la copia dei dati sulla Scrivania, rimetti le impostazioni com'erano.
2. Di' all'utente com'è andata, in poche righe, e chiedi se pubblicare. Non pubblicare senza il suo sì.
3. Prepara l'app per tutti i Mac (Intel e Apple): `sh scripts/mac-build.sh --publish`. Fa passare i test, compila e la lascia in una
   bozza di release, che nessuno vede. Vuole tutto già su `main`. Se poi fai un altro push, rilancialo.
4. Con il sì dell'utente, e quando l'azione «Windows» dello stesso commit è finita bene (`gh run list --limit 4`), pubblica.
   Se per quel commit non c'è, perché cambiava solo file .md, avviala prima con `gh workflow run windows.yml`:

       gh workflow run release.yml -f notes="- Ctrl+Z (Cmd+Z su Mac) annulla ogni modifica fatta in Phrase X, anche alle scorciatoie e alle impostazioni. Ctrl+Y (Cmd+Maiusc+Z) la rifà.
       - Windows: scorciatoie con Fn + una lettera sui portatili MSI.
       - Le scorciatoie della ricerca e degli appunti si possono togliere."

5. Controlla che la release v0.4.5 abbia i file per Windows e per Mac e `latest.json`.
6. Togli questo file da GitHub: `git rm MAC.md`, in `HANDOFF.md` metti 0.4.5 come versione corrente, commit e push su `main`.
