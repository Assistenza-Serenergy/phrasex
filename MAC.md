# Phrase X sul Mac: installare, provare, preparare il progetto

Istruzioni per Claude Code sul Mac di Marco. Phrase X scrive frasi al posto delle abbreviazioni. Sul Mac c'è già una versione
di prova: va sostituita con la 0.3.0 e provata. Poi questo Mac va preparato per lavorare a tutto il progetto, versione Windows
compresa. Parla in italiano, in modo breve, un passo alla volta.

## Regole
- In questo giro non correggere il codice: prova e annota. Le correzioni si stanno facendo sull'altro computer.
- Non toccare il database dei permessi (TCC.db), non disattivare protezioni di macOS, non lanciare `scripts/mac-try.sh`.
- Permesso di Accessibilità, password e accessi (Google, GitHub) li fa Marco: digli dove cliccare e aspetta.
- Dopo l'accesso a Google compaiono le sue frasi vere: non modificarle, non cancellarle, non copiarle nei risultati.
  Per le prove crea una frase «Prova Mac», abbreviazione `pmac`, testo `prova dal Mac`, e alla fine cancella solo quella.
- Se puoi usare mouse e tastiera fai tu le prove, altrimenti chiedile a Marco una per una.

## 1. Installa la 0.3.0
1. Annota `sw_vers`, `uname -m`, la lingua della tastiera e la versione di Phrase X installata ora.
2. Scarica con `curl`, non con il browser:

       cd "$(mktemp -d)"
       curl -fLO https://github.com/Assistenza-Serenergy/phrasex/releases/download/mac-prova/PhraseX_0.3.0_universal.app.tar.gz
       tar -xzf PhraseX_0.3.0_universal.app.tar.gz
       codesign --verify --strict "Phrase X.app" && echo "firma a posto"

   Errore 404: l'app non è ancora pronta. Fai prima la parte 3 e poi riprova. Firma non valida: fermati e dillo a Marco.
3. Chiudi Phrase X (`pkill -x phrasex-app`) e copia i dati: `~/Library/Application Support/PhraseX` in `~/Desktop/PhraseX-copia`.
4. Sposta la versione di prova nel Cestino (è in `/Applications` o `~/Applications`), metti la nuova in `/Applications` e aprila.
5. Annota se macOS la blocca e con quale messaggio.

## 2. Prove (per ognuna: OK, oppure cosa è successo)
1. La finestra si vede bene e ci sono le frasi di prima. La firma è cambiata, quindi l'app deve chiedere di nuovo il permesso:
   Marco lo dà dal pulsante «Dai il permesso». Le abbreviazioni funzionano subito, senza riavviare l'app?
2. In TextEdit `btw` diventa `by the way`. Idem nel browser, in Note e in un'altra app che Marco usa.
3. Scrivendo in fretta e con le lettere accentate non si perde e non si raddoppia niente.
4. Ctrl+Shift+Spazio apre la ricerca: scrivi `way`, premi Invio, la frase viene inserita.
5. **La più importante.** TextEdit a schermo intero (pulsante verde) e ripeti la prova 4. Poi con un'altra app a schermo intero.
   Annota se la ricerca compare, se la frase viene inserita e se il cursore resta nel testo.
6. Ctrl+Option+V apre gli appunti: inserisci un testo e un'immagine copiati prima.
7. Icona nella barra in alto: il clic sinistro apre la finestra, il destro il menu.
8. «Accedi con Google»: si apre il browser, Marco fa l'accesso, poi l'app mostra il suo nome e le sue frasi.
9. Crea «Prova Mac» e prova `pmac`. Chiedi a Marco se è arrivata anche sul PC Windows, poi cancellala.
10. Chiudi e riapri l'app: permesso e accesso sono rimasti?
11. Marco spegne e riaccende Phrase X in Impostazioni di Sistema > Privacy e sicurezza > Accessibilità: le abbreviazioni
    ripartono da sole?

Se qualcosa non va, annota ora e passi, e guarda:

    log show --last 5m --style compact --predicate 'process == "phrasex-app" AND NOT subsystem BEGINSWITH "com.apple.WebKit"' | tail -200
    ls -t ~/Library/Logs/DiagnosticReports | grep -i phrasex

## 3. Prepara il progetto
1. Controlla cosa manca tra strumenti da riga di comando di Xcode, Rust (rustup), Node 24 e `gh`. Di' a Marco cosa installeresti
   e aspetta il suo sì.
2. Marco accede a GitHub con `gh auth login` (account Assistenza-Serenergy), poi:

       gh auth setup-git
       gh repo clone Assistenza-Serenergy/phrasex ~/Desktop/PhraseX
       cd ~/Desktop/PhraseX && git switch mac   # se il ramo non c'è più, resta su main
       cd app && npm ci

3. Leggi `HANDOFF.md`, soprattutto «Two computers»: dice come si lavora dai due computer, come si crea anche la versione Windows e
   come si pubblica. Imposta nome ed email di git uguali a quelli degli ultimi commit.
4. Controlla che passino `cargo test --workspace` e, in `app`, `node node_modules/typescript/bin/tsc --noEmit`.
5. Per pubblicare una release servono le chiavi che Marco copia dal PC con una chiavetta: la cartella `.tauri` in `~/.tauri`, e
   `google-oauth.json` e `firebase.json` in `app/src-tauri`. Non mostrarne il contenuto e non caricarle da nessuna parte.
   Se non le ha con sé, vai avanti: servono solo più tardi.

## 4. Risultati
Scrivi `RISULTATI-MAC.md` nella cartella del progetto: versione di macOS, processore, una riga per ogni prova, i dettagli dei soli
problemi. Il progetto è pubblico: niente email, nomi o testi delle frasi. Mostralo a Marco e, dopo il suo sì, caricalo sul ramo
`mac` con `git pull --rebase`, commit e push, così l'altro computer lo legge. Lascia installata la 0.3.0.

## 5. Pulizia (chiesta da Marco)
Solo quando la 0.3.0 è installata e i risultati sono sul ramo `mac`: togli da GitHub questo file e l'app di prova. Devono restare il
progetto e le release vere (`v...`): non toccare altro.

    r=Assistenza-Serenergy/phrasex
    gh release delete mac-prova --repo $r --cleanup-tag --yes
    for b in main mac; do
      gh api -X DELETE repos/$r/contents/MAC.md -f branch=$b -f message="MAC.md non serve più" \
        -f sha="$(gh api "repos/$r/contents/MAC.md?ref=$b" --jq .sha)"
    done
    git pull --rebase

Togli anche la cartella temporanea del download e, quando Marco conferma che le sue frasi ci sono tutte, `~/Desktop/PhraseX-copia`.
Il file dei risultati e il ramo `mac` li toglie l'altro computer quando pubblica la versione definitiva.
