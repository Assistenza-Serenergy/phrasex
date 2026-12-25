# Phrase X sul Mac: installare, provare, finire la versione Mac

Istruzioni per Claude Code sul Mac di Marco. Phrase X scrive frasi al posto delle abbreviazioni. Sul Mac c'è già una versione
di prova: va sostituita con la 0.3.0 e provata. Da adesso la versione Mac si finisce qui, non più sul PC Windows: correzioni,
prove e pubblicazione le fai tu. Parla in italiano, in modo breve, un passo alla volta.

## Regole
- Prima fai tutte le prove e annota, poi correggi (parte 4).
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
2. Marco accede a GitHub con `gh auth login -h github.com -p https --web -s workflow` (account Assistenza-Serenergy), poi:

       gh auth setup-git
       gh repo clone Assistenza-Serenergy/phrasex ~/Desktop/PhraseX
       cd ~/Desktop/PhraseX && git switch mac   # se il ramo non c'è più, resta su main
       cd app && npm ci

3. Leggi `HANDOFF.md`, soprattutto «Two computers»: dice come si lavora dai due computer, come si crea anche la versione Windows e
   come si pubblica. Imposta nome ed email di git uguali a quelli degli ultimi commit.
4. Controlla che passino `cargo test --workspace` e, in `app`, `node node_modules/typescript/bin/tsc --noEmit`.
5. Non servono chiavi né file da copiare: sono tra i segreti di GitHub, che compila e pubblica. L'app da provare sul Mac dopo una
   correzione si prende dall'azione «Mac»: `gh run download <numero> --name phrasex-mac` (firma giusta, accesso Google compreso).

## 4. Finisci la versione Mac
Lavora sul ramo `mac`. A ogni push GitHub compila tutto e prova l'app su macOS 15, 26 e 27 (azione «Mac»; risultati e schermate
negli allegati `try-...`, si scaricano con `gh run download`). Un push nuovo interrompe le prove in corso.
1. **Problema aperto, su macOS 15 e 27** (azione «Mac» 51840596176, 25 dicembre): se il permesso viene tolto con `tccutil reset`,
   come fa anche il pulsante «Dai il permesso», e poi ridato con l'app aperta, le abbreviazioni non ripartono (`btw` resta `btw`).
   Dopo aver riavviato l'app funziona tutto, anche la ricerca a schermo intero: lo schermo intero non c'entra. Spegnere e
   riaccendere l'interruttore invece funziona. Ipotesi da verificare: macOS ricorda il rifiuto per quel processo; se è così, l'app
   può riavviarsi da sola quando il permesso torna. Codice: `crates/listener/src/mac.rs` (`permission_missing`,
   `ask_permission`, `listen`, `post`).
   Altri controlli falliti in quell'azione, da chiarire:
   - Tastiera italiana: su 15 e 27 falliscono i controlli con i tasti veri (`hand 0 keys ...` in `scripts/mac-try.sh`), aggiunti in
     quel giro; su 15 falliscono anche tutti quelli dopo, fino agli appunti. Prima passavano: guarda per primo il controllo nuovo,
     ma prova `perchè` con una tastiera italiana vera prima di dire che l'app è a posto.
   - Accesso Google su 27: sullo schermo piccolo il pulsante mostra solo l'icona e la prova non lo trova. Su 15 si apre.
   - macOS 26: la prova non è mai partita (annullata mentre era in coda), quindi la 0.3.0 lì non è ancora provata.
2. Appena corretto e ancora da vedere sul Mac: il nome di una frase nuova resta sempre selezionato, anche scrivendo subito.
3. Correggi quello che esce dalle prove, poi ripeti sul Mac quelle toccate. Ogni commit deve passare test e controllo dei tipi.
4. Il logo nel Dock da macOS 26 finisce su un riquadro grigio, messo dal sistema. Prima di cambiarlo mostra un'anteprima a Marco.

## 5. Pubblica la 0.3.0 (Mac e Windows insieme)
Marco vuole la versione definitiva su GitHub, con l'accesso Google. Chiedigli un ultimo sì subito prima del punto 4: i PC Windows
che hanno già Phrase X si vedranno proporre l'aggiornamento.
1. I testi del sito e della privacy per il Mac sono pronti sul ramo `sito-mac` (solo `docs/`), non ancora approvati: mostra a
   Marco un'anteprima. Se dice di sì uniscili e aggiorna la data in `privacy.html`, altrimenti lasciali fuori.
2. Aggiorna `HANDOFF.md` (versione, macOS non più solo sul ramo `mac`, cose imparate).
3. Porta tutto su `main` in un solo commit: `git switch main && git pull && git merge --squash mac`, poi `git rm MAC.md`, commit e
   push. Aspetta che le azioni «Mac» e «Windows» di quel commit finiscano bene.
4. `gh workflow run release.yml -f notes="novità in breve"`: pubblica GitHub da solo. Quando ha finito controlla che la release `v0.3.0` abbia
   installer Windows, `.dmg`, `.app.tar.gz` e `latest.json`, e che funzioni il comando di installazione scritto in `HANDOFF.md`.

## 6. Pulizia (chiesta da Marco)
Dopo la pubblicazione su GitHub devono restare solo il progetto e le release vere (`v...`):

    gh release delete mac-prova --repo Assistenza-Serenergy/phrasex --cleanup-tag --yes
    git push origin --delete mac sito-mac

Cancella anche ogni chiave o file di prova rimasto fuori posto: nel progetto, nella sua storia, tra gli allegati delle release e sul
Mac non devono esserci `*.key`, `*.p12`, `google-oauth.json` o `firebase.json`. Se ne trovi uno su GitHub avvisa subito Marco. I
segreti cifrati (`gh secret list`) invece restano: nessuno può leggerli e senza non si pubblicano le versioni future.

Controlla prima che tutto il lavoro del ramo `mac` sia su `main`, e che `MAC.md` lì non ci sia più. Quando Marco conferma che le sue
frasi ci sono tutte, togli anche `~/Desktop/PhraseX-copia` e la cartella temporanea del download.
