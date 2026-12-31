package dev.jait.mobile.wear;

/** Only the public identity and reporting information needed for a watch call. */
final class WearCallAgent {
    final String id, name, avatar, role, reportsToId;
    final boolean paused;

    WearCallAgent(String id, String name, String avatar, String role, String reportsToId, boolean paused) {
        this.id = id;
        this.name = name;
        this.avatar = avatar;
        this.role = role;
        this.reportsToId = reportsToId;
        this.paused = paused;
    }

    static WearCallAgent fromChat(WearSnapshotStore.Chat chat) {
        return new WearCallAgent(chat.agentId, chat.agentName.isEmpty() ? chat.title : chat.agentName,
            chat.avatar, "", "", false);
    }
}
