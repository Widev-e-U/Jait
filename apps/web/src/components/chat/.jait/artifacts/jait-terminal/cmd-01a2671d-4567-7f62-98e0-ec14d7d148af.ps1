export PAGER=cat MANPAGER=cat GIT_PAGER=cat LESS=-FRX EDITOR=true VISUAL=true GIT_EDITOR=true SUDO_EDITOR=true GIT_MERGE_AUTOEDIT=no SVN_EDITOR=true HGEDITOR=true CVSEDITOR=true;
cd /home/jakob/jait && git add -A && git commit -q -F - <<'MSG' && git log --oneline -1
feat: land pending team chat, floor plan, and terminal work

- team chat: creating a room moves to the Agents & Team Chats header, with a
  shared create dialog used by both the header and the Team Chats panel
- floor plans replace the architecture page across web and gateway
- terminal: program status panel and provider login terminal updates
- gateway: execution session and floor plan services, chat crash recovery
MSG