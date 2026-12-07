package commanderlab.bridge;

import java.io.BufferedReader;
import java.io.File;
import java.io.InputStreamReader;
import java.io.PrintStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.EnumSet;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

import com.google.gson.Gson;
import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;

import forge.GuiDesktop;
import forge.deck.Deck;
import forge.deck.io.DeckSerializer;
import forge.game.GameRules;
import forge.game.GameType;
import forge.game.player.RegisteredPlayer;
import forge.gamemodes.match.HostedMatch;
import forge.gui.GuiBase;
import forge.gui.interfaces.IGuiGame;
import forge.model.FModel;
import forge.player.GamePlayerUtil;
import forge.player.LobbyPlayerHuman;

/**
 * Commander Lab's Forge bridge. One process runs one game.
 *
 * <p>In (stdin, one JSON object per line):
 * <ul>
 * <li>{"cmd":"start","format":"Commander","seats":[{"name":"Ari","deck":"/path/p1.dck","human":true}, …]}</li>
 * <li>{"cmd":"act","seat":0,"kind":"card|player|stack|ability|ok|cancel|mana|undo|concede|alpha","id":123}</li>
 * <li>{"cmd":"reply","seat":0,"id":7,"value":…} answers a question ("ask" below)</li>
 * <li>{"cmd":"stops","seat":0,"phases":["MAIN1",…],"opponents":["END_OF_TURN"]} sets where the seat gets priority</li>
 * <li>{"cmd":"quit"}</li>
 * </ul>
 * Out (stdout, one JSON object per line): {"type":"ready"}, {"type":"state","seat":0,…} (the whole table as that seat
 * may see it), {"type":"ask","seat":0,"id":7,"kind":…} (a question that blocks the game until answered),
 * {"type":"message","seat":0,…}, {"type":"over",…}, {"type":"error","message":…}.
 */
public final class Bridge {
    static final Gson GSON = new Gson();
    private static PrintStream out;
    static final Map<Integer, JsonGui> SEATS = new HashMap<>();

    private Bridge() {}

    /** Write one message line; every thread goes through here. */
    static synchronized void send(final JsonObject message) {
        out.println(GSON.toJson(message));
        out.flush();
    }

    static void error(final String message) {
        final JsonObject o = new JsonObject();
        o.addProperty("type", "error");
        o.addProperty("message", message);
        send(o);
    }

    public static void main(final String[] args) throws Exception {
        // Forge prints its own logging to stdout; keep stdout for our protocol only.
        out = new PrintStream(new java.io.FileOutputStream(java.io.FileDescriptor.out), true, StandardCharsets.UTF_8);
        System.setOut(System.err);
        System.setProperty("java.awt.headless", "true");

        GuiBase.setInterface(new GuiDesktop());
        FModel.initialize(null, null);

        final JsonObject ready = new JsonObject();
        ready.addProperty("type", "ready");
        ready.addProperty("protocol", 1);
        send(ready);

        final BufferedReader in = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8));
        String line;
        while ((line = in.readLine()) != null) {
            line = line.trim();
            if (line.isEmpty()) {
                continue;
            }
            try {
                final JsonObject cmd = JsonParser.parseString(line).getAsJsonObject();
                final String name = cmd.get("cmd").getAsString();
                switch (name) {
                    case "start" -> start(cmd);
                    case "act" -> seat(cmd).act(cmd);
                    case "reply" -> seat(cmd).reply(cmd.get("id").getAsInt(), cmd.get("value"));
                    case "stops" -> seat(cmd).setStops(cmd);
                    case "resync" -> seat(cmd).sendState();
                    case "quit" -> {
                        System.exit(0);
                        return;
                    }
                    default -> error("Unknown command " + name);
                }
            } catch (final Throwable t) {
                t.printStackTrace();
                error(t.toString());
            }
        }
        System.exit(0);
    }

    private static JsonGui seat(final JsonObject cmd) {
        final JsonGui gui = SEATS.get(cmd.get("seat").getAsInt());
        if (gui == null) {
            throw new IllegalArgumentException("No human player in seat " + cmd.get("seat"));
        }
        return gui;
    }

    private static void start(final JsonObject cmd) {
        final String format = cmd.has("format") ? cmd.get("format").getAsString() : "Commander";
        final GameType type = GameType.valueOf(format);
        final GameRules rules = new GameRules(type);
        rules.setAppliedVariants(EnumSet.of(type));
        rules.setGamesPerMatch(1);

        final List<RegisteredPlayer> players = new ArrayList<>();
        final Map<RegisteredPlayer, IGuiGame> guis = new HashMap<>();
        final JsonArray seats = cmd.getAsJsonArray("seats");
        for (int i = 0; i < seats.size(); i++) {
            final JsonObject s = seats.get(i).getAsJsonObject();
            final String name = s.get("name").getAsString();
            final Deck deck = DeckSerializer.fromFile(new File(s.get("deck").getAsString()));
            if (deck == null) {
                throw new IllegalArgumentException("Couldn't read the deck for " + name);
            }
            final RegisteredPlayer rp = type == GameType.Commander ? RegisteredPlayer.forCommander(deck) : new RegisteredPlayer(deck);
            final boolean human = s.has("human") && s.get("human").getAsBoolean();
            if (human) {
                rp.setPlayer(new LobbyPlayerHuman(name));
                final JsonGui gui = new JsonGui(i, name);
                SEATS.put(i, gui);
                guis.put(rp, gui);
            } else {
                rp.setPlayer(GamePlayerUtil.createAiPlayer(name, i));
            }
            players.add(rp);
        }
        final HostedMatch match = new HostedMatch();
        JsonGui.MATCH = match;
        match.startMatch(rules, null, players, guis, null);
    }

    static JsonElement json(final Object o) {
        return GSON.toJsonTree(o);
    }
}
