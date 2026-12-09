# Sicherheit

Sicherheitslücken bitte nicht als öffentliches Issue melden, sondern über
**Security → Report a vulnerability** auf der GitHub-Seite des Repositorys (private Meldung).
Antwort in der Regel innerhalb einer Woche.

Unterstützt wird die jeweils neueste Version.

## Was myDE ausführt

myDE startet Programme des Systems: Compiler, Debugger, Formatierer und Sprachserver. clangd startet
von selbst; alle anderen Sprachserver erst, wenn sie in `config.toml` eingetragen sind, weil sie Code
des geöffneten Projekts ausführen können (z. B. `build.rs`, `node_modules`). Bauen und Starten
(`Shift+F10`) führt den Code und die Makefiles des Projekts aus – fremde Projekte also nur öffnen,
nicht ungeprüft starten. Git ruft myDE in einem Repository nur auf, wenn dessen `.git/config` keine
Programme starten kann (Erlaubnisliste in `crates/myde-core/src/git.rs`, z. B. gegen
`core.fsmonitor`). Einstellungen in `config/` neben dem Programm werden nur gelesen, wenn der Ordner
nicht für andere beschreibbar ist.

Bekannte, bewertete Hinweise zu Abhängigkeiten: `.cargo/audit.toml`.
