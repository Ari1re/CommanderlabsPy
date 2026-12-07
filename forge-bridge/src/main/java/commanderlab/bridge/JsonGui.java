package commanderlab.bridge;

import java.util.ArrayList;
import java.util.Collection;
import java.util.EnumSet;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;

import forge.LobbyPlayer;
import forge.card.CardStateName;
import forge.deck.CardPool;
import forge.game.GameEntityView;
import forge.game.GameLogEntry;
import forge.game.GameView;
import forge.game.card.CardView;
import forge.game.card.CardView.CardStateView;
import forge.game.card.CounterType;
import forge.game.combat.CombatView;
import forge.game.event.GameEvent;
import forge.game.phase.PhaseType;
import forge.game.player.DelayedReveal;
import forge.game.player.IHasIcon;
import forge.game.player.PlayerView;
import forge.game.spellability.SpellAbilityView;
import forge.game.spellability.StackItemView;
import forge.game.zone.ZoneType;
import forge.gamemodes.match.AbstractGuiGame;
import forge.gamemodes.match.HostedMatch;
import forge.gamemodes.match.Selection;
import forge.interfaces.IGameController;
import forge.item.PaperCard;
import forge.localinstance.skin.FSkinProp;
import forge.trackable.TrackableCollection;
import forge.trackable.TrackableObject;
import forge.util.FSerializableFunction;
import forge.util.ITriggerEvent;

/**
 * The game as one human seat sees it, as JSON. Forge calls this like its own
 * window; every change schedules a fresh "state" message, and every dialog is
 * sent as an "ask" that blocks the game thread until Commander Lab replies.
 */
public final class JsonGui extends AbstractGuiGame {
    static volatile HostedMatch MATCH;
    private static final ScheduledExecutorService TIMER = Executors.newSingleThreadScheduledExecutor(r -> {
        final Thread t = new Thread(r, "bridge-state");
        t.setDaemon(true);
        return t;
    });
    private static final AtomicInteger ASK_IDS = new AtomicInteger();

    private final int seat;
    private final String name;
    private final AtomicBoolean pending = new AtomicBoolean();
    private final Map<Integer, CompletableFuture<JsonElement>> asks = new ConcurrentHashMap<>();
    /** Phases this seat stops in on its own turn / opponents' turns (with an empty stack). */
    private Set<PhaseType> ownStops = EnumSet.of(PhaseType.MAIN1, PhaseType.MAIN2);
    private Set<PhaseType> opponentStops = EnumSet.of(PhaseType.END_OF_TURN);

    private String prompt = "";
    /** Goes up with every new prompt, so a client can tell a repeated prompt from the same one. */
    private final AtomicInteger promptSeq = new AtomicInteger();
    private Integer promptCard;
    private String okLabel = "OK";
    private String cancelLabel = "Cancel";
    private boolean okEnabled;
    private boolean cancelEnabled;
    private final List<String> messages = new ArrayList<>();
    private JsonObject over;

    JsonGui(final int seat, final String name) {
        this.seat = seat;
        this.name = name;
    }

    // ---- messages to Commander Lab ----

    /** Coalesce bursts of updates into one state message. */
    private void dirty() {
        if (pending.compareAndSet(false, true)) {
            TIMER.schedule(() -> {
                pending.set(false);
                sendState();
            }, 40, TimeUnit.MILLISECONDS);
        }
    }

    void sendState() {
        for (int attempt = 0; attempt < 3; attempt++) {
            try {
                Bridge.send(state());
                return;
            } catch (final RuntimeException e) {
                // The game thread changed something mid-read; read again.
                if (attempt == 2) {
                    Bridge.error("state: " + e);
                }
            }
        }
    }

    private JsonObject base(final String type) {
        final JsonObject o = new JsonObject();
        o.addProperty("type", type);
        o.addProperty("seat", seat);
        return o;
    }

    private JsonObject state() {
        final JsonObject o = base("state");
        final GameView game = getGameView();
        if (game == null) {
            return o;
        }
        o.addProperty("turn", game.getTurn());
        o.addProperty("phase", game.getPhase() == null ? null : game.getPhase().name());
        o.addProperty("active", game.getPlayerTurn() == null ? null : game.getPlayerTurn().getId());
        o.addProperty("me", getCurrentPlayer() == null ? null : getCurrentPlayer().getId());
        o.addProperty("gameOver", game.isGameOver());

        final JsonArray players = new JsonArray();
        for (final PlayerView p : game.getPlayers()) {
            players.add(player(p, game));
        }
        o.add("players", players);

        final JsonArray stack = new JsonArray();
        if (game.getStack() != null) {
            for (final StackItemView s : game.getStack()) {
                final JsonObject item = new JsonObject();
                item.addProperty("id", s.getId());
                item.addProperty("text", s.getText());
                item.addProperty("ability", s.isAbility());
                item.addProperty("trigger", s.isTrigger());
                if (s.getSourceCard() != null) {
                    item.add("source", card(s.getSourceCard()));
                }
                if (s.getActivatingPlayer() != null) {
                    item.addProperty("player", s.getActivatingPlayer().getId());
                }
                final JsonArray targets = new JsonArray();
                if (s.getTargetCards() != null) {
                    for (final CardView c : s.getTargetCards()) {
                        targets.add(c.getId());
                    }
                }
                item.add("targetCards", targets);
                final JsonArray targetPlayers = new JsonArray();
                if (s.getTargetPlayers() != null) {
                    for (final PlayerView p : s.getTargetPlayers()) {
                        targetPlayers.add(p.getId());
                    }
                }
                item.add("targetPlayers", targetPlayers);
                stack.add(item);
            }
        }
        o.add("stack", stack);

        final JsonArray combat = new JsonArray();
        final CombatView cv = game.getCombat();
        if (cv != null) {
            for (final CardView attacker : cv.getAttackers()) {
                final JsonObject a = new JsonObject();
                a.addProperty("attacker", attacker.getId());
                final GameEntityView defender = cv.getDefender(attacker);
                if (defender != null) {
                    a.addProperty("defender", defender.getId());
                    a.addProperty("defenderIsPlayer", defender instanceof PlayerView);
                }
                final JsonArray blockers = new JsonArray();
                if (cv.getBlockers(attacker) != null) {
                    for (final CardView b : cv.getBlockers(attacker)) {
                        blockers.add(b.getId());
                    }
                }
                a.add("blockers", blockers);
                combat.add(a);
            }
        }
        o.add("combat", combat);

        final JsonObject p = new JsonObject();
        p.addProperty("seq", promptSeq.get());
        p.addProperty("message", prompt);
        if (promptCard != null) {
            p.addProperty("card", promptCard);
        }
        p.addProperty("ok", okEnabled ? okLabel : null);
        p.addProperty("cancel", cancelEnabled ? cancelLabel : null);
        final Selection sel = getSelection();
        if (sel != null) {
            p.add("selectable", ids(sel.cards()));
            p.addProperty("min", sel.min());
            p.addProperty("max", sel.max());
            p.add("targets", ids(sel.targets()));
            p.add("chosen", ids(sel.chosen()));
            p.add("actionable", ids(sel.actionable()));
        }
        o.add("prompt", p);

        final JsonArray log = new JsonArray();
        if (game.getGameLog() != null) {
            final List<GameLogEntry> entries = game.getGameLog().getLogEntries(null);
            for (int i = 0; i < Math.min(40, entries.size()); i++) {
                log.add(entries.get(i).message());
            }
        }
        o.add("log", log);

        synchronized (messages) {
            final JsonArray m = new JsonArray();
            messages.forEach(m::add);
            o.add("messages", m);
        }
        if (over != null) {
            o.add("over", over);
        }
        return o;
    }

    private static JsonArray ids(final Iterable<? extends TrackableObject> objects) {
        final JsonArray a = new JsonArray();
        if (objects != null) {
            for (final TrackableObject t : objects) {
                a.add(t.getId());
            }
        }
        return a;
    }

    private JsonObject player(final PlayerView p, final GameView game) {
        final JsonObject o = new JsonObject();
        o.addProperty("id", p.getId());
        o.addProperty("name", p.getLobbyPlayerName());
        o.addProperty("ai", p.isAI());
        o.addProperty("life", p.getLife());
        o.addProperty("poison", p.getCounters(forge.game.card.CounterEnumType.POISON));
        o.addProperty("lost", p.getHasLost());
        o.addProperty("priority", p.getHasPriority());
        o.addProperty("handCount", p.getZoneSize(ZoneType.Hand));
        o.addProperty("libraryCount", p.getZoneSize(ZoneType.Library));
        o.addProperty("landsPlayed", p.getNumLandThisTurn());
        final JsonObject mana = new JsonObject();
        final String[] colors = {"W", "U", "B", "R", "G", "C"};
        final byte[] bits = {forge.card.MagicColor.WHITE, forge.card.MagicColor.BLUE, forge.card.MagicColor.BLACK,
            forge.card.MagicColor.RED, forge.card.MagicColor.GREEN, forge.card.MagicColor.COLORLESS};
        for (int i = 0; i < colors.length; i++) {
            final int n = p.getMana(bits[i]);
            if (n > 0) {
                mana.addProperty(colors[i], n);
            }
        }
        o.add("mana", mana);
        final JsonArray commanderDamage = new JsonArray();
        for (final PlayerView other : game.getPlayers()) {
            if (other.getCommanders() == null) {
                continue;
            }
            for (final CardView commander : other.getCommanders()) {
                final int dmg = p.getCommanderDamage(commander);
                if (dmg > 0) {
                    final JsonObject d = new JsonObject();
                    d.addProperty("from", commander.getId());
                    d.addProperty("name", commander.getName());
                    d.addProperty("damage", dmg);
                    commanderDamage.add(d);
                }
            }
        }
        o.add("commanderDamage", commanderDamage);
        o.add("battlefield", cards(p.getBattlefield()));
        o.add("hand", cards(p.getHand()));
        o.add("graveyard", cards(p.getGraveyard()));
        o.add("exile", cards(p.getExile()));
        o.add("command", cards(p.getCommand()));
        return o;
    }

    private JsonArray cards(final Iterable<CardView> cards) {
        final JsonArray a = new JsonArray();
        if (cards != null) {
            for (final CardView c : cards) {
                a.add(card(c));
            }
        }
        return a;
    }

    /** A card; one this seat may not see is only its id (and that it's face down). */
    private JsonObject card(final CardView c) {
        final JsonObject o = new JsonObject();
        o.addProperty("id", c.getId());
        if (!mayView(c)) {
            o.addProperty("hidden", true);
            o.addProperty("tapped", c.isTapped());
            return o;
        }
        final CardStateView s = c.getCurrentState();
        o.addProperty("name", s.getName());
        if (c.isFaceDown()) {
            o.addProperty("faceDown", true);
            if (c.getAlternateState() != null) {
                o.addProperty("realName", c.getAlternateState().getName());
            }
        }
        o.addProperty("set", s.getSetCode());
        o.addProperty("type", s.getType() == null ? "" : s.getType().toString());
        o.addProperty("cost", s.getManaCost() == null ? "" : s.getManaCost().getShortString());
        o.addProperty("text", c.getText());
        if (s.getType() != null && (s.getType().isCreature() || s.getType().hasSubtype("Vehicle"))) {
            o.addProperty("power", s.getPower());
            o.addProperty("toughness", s.getToughness());
        }
        if (s.getLoyalty() != null && !s.getLoyalty().isEmpty() && s.getType() != null && s.getType().isPlaneswalker()) {
            o.addProperty("loyalty", s.getLoyalty());
        }
        o.addProperty("tapped", c.isTapped());
        if (c.isSick()) {
            o.addProperty("sick", true);
        }
        if (c.isToken()) {
            o.addProperty("token", true);
        }
        if (c.isCommander()) {
            o.addProperty("commander", true);
        }
        if (c.getDamage() > 0) {
            o.addProperty("damage", c.getDamage());
        }
        if (c.isAttacking()) {
            o.addProperty("attacking", true);
        }
        if (c.isBlocking()) {
            o.addProperty("blocking", true);
        }
        if (c.getCurrentState().getState() == CardStateName.Backside) {
            o.addProperty("back", true);
        }
        if (c.getController() != null) {
            o.addProperty("controller", c.getController().getId());
        }
        if (c.getOwner() != null) {
            o.addProperty("owner", c.getOwner().getId());
        }
        if (c.getAttachedTo() != null) {
            o.addProperty("attachedTo", c.getAttachedTo().getId());
        }
        if (c.getCounters() != null && !c.getCounters().isEmpty()) {
            final JsonObject counters = new JsonObject();
            for (final CounterType t : c.getCounters().elementSet()) {
                counters.addProperty(t.getName(), c.getCounters().count(t));
            }
            o.add("counters", counters);
        }
        return o;
    }

    // ---- questions (block the game thread) ----

    /** Send a question and wait for Commander Lab's answer. */
    private JsonElement ask(final String kind, final JsonObject details) {
        final int id = ASK_IDS.incrementAndGet();
        final CompletableFuture<JsonElement> answer = new CompletableFuture<>();
        asks.put(id, answer);
        final JsonObject o = base("ask");
        o.addProperty("id", id);
        o.addProperty("kind", kind);
        for (final Map.Entry<String, JsonElement> e : details.entrySet()) {
            o.add(e.getKey(), e.getValue());
        }
        Bridge.send(o);
        try {
            return answer.get();
        } catch (final Exception e) {
            return null;
        } finally {
            asks.remove(id);
        }
    }

    void reply(final int id, final JsonElement value) {
        final CompletableFuture<JsonElement> f = asks.get(id);
        if (f != null) {
            f.complete(value);
        }
    }

    /** A choice as JSON: its label and, for cards and players, the id. */
    private JsonObject option(final Object item, final String label) {
        final JsonObject o = new JsonObject();
        o.addProperty("label", label);
        if (item instanceof CardView c) {
            o.add("card", card(c));
        } else if (item instanceof PlayerView p) {
            o.addProperty("player", p.getId());
        } else if (item instanceof GameEntityView g) {
            o.addProperty("entity", g.getId());
        }
        return o;
    }

    private <T> JsonArray options(final List<T> items, final FSerializableFunction<T, String> display) {
        final JsonArray a = new JsonArray();
        for (final T item : items) {
            a.add(option(item, display != null ? display.apply(item) : String.valueOf(item)));
        }
        return a;
    }

    /** Indices from a reply (a list, or one number). */
    private static List<Integer> indices(final JsonElement e) {
        final List<Integer> list = new ArrayList<>();
        if (e == null || e.isJsonNull()) {
            return list;
        }
        if (e.isJsonArray()) {
            for (final JsonElement x : e.getAsJsonArray()) {
                list.add(x.getAsInt());
            }
        } else {
            list.add(e.getAsInt());
        }
        return list;
    }

    private static <T> List<T> pick(final List<T> items, final List<Integer> idx) {
        final List<T> out = new ArrayList<>();
        for (final int i : idx) {
            if (i >= 0 && i < items.size()) {
                out.add(items.get(i));
            }
        }
        return out;
    }

    @Override
    public <T> List<T> getChoices(final String message, final int min, final int max, final List<T> choices, final List<T> selected, final FSerializableFunction<T, String> display) {
        if (choices == null || choices.isEmpty()) {
            return new ArrayList<>();
        }
        // Forge's "the AI can't play these cards well" list is a notice, not a question.
        if (max == 0 || (message != null && message.startsWith("AI can't play these cards well"))) {
            message(message + ": " + String.join(", ", choices.stream().map(String::valueOf).toList()), "");
            return new ArrayList<>();
        }
        final JsonObject d = new JsonObject();
        d.addProperty("message", message);
        d.addProperty("min", min);
        d.addProperty("max", max);
        d.add("options", options(choices, display));
        return pick(choices, indices(ask("choose", d)));
    }

    @Override
    public <T> OrderResult<T> order(final String title, final String top, final int remainingObjectsMin, final int remainingObjectsMax, final List<T> sourceChoices, final List<T> destChoices, final CardView referenceCard, final boolean sideboardingMode, final boolean showRememberCheckbox) {
        final List<T> all = new ArrayList<>(sourceChoices);
        if (destChoices != null) {
            all.addAll(destChoices);
        }
        final JsonObject d = new JsonObject();
        d.addProperty("message", title);
        d.addProperty("top", top);
        d.add("options", options(all, null));
        final List<Integer> idx = indices(ask("order", d));
        final List<T> ordered = idx.isEmpty() ? all : pick(all, idx);
        return new OrderResult<>(ordered, false);
    }

    @Override
    public boolean confirm(final CardView c, final String question, final boolean defaultIsYes, final List<String> options) {
        final List<String> opts = options == null || options.isEmpty() ? List.of("Yes", "No") : options;
        final JsonObject d = new JsonObject();
        d.addProperty("message", question);
        if (c != null) {
            d.add("card", card(c));
        }
        d.add("options", options(opts, null));
        d.addProperty("default", defaultIsYes ? 0 : 1);
        final List<Integer> idx = indices(ask("confirm", d));
        return idx.isEmpty() ? defaultIsYes : idx.get(0) == 0;
    }

    @Override
    public boolean showConfirmDialog(final String message, final String title, final String yesButtonText, final String noButtonText, final boolean defaultYes) {
        return confirm(null, (title == null || title.isEmpty() ? "" : title + ": ") + message, defaultYes, List.of(yesButtonText, noButtonText));
    }

    @Override
    public int showOptionDialog(final String message, final String title, final FSkinProp icon, final List<String> options, final int defaultOption) {
        final JsonObject d = new JsonObject();
        d.addProperty("message", (title == null || title.isEmpty() ? "" : title + ": ") + message);
        d.add("options", options(options, null));
        d.addProperty("default", defaultOption);
        final List<Integer> idx = indices(ask("confirm", d));
        return idx.isEmpty() ? defaultOption : idx.get(0);
    }

    @Override
    public String showInputDialog(final String message, final String title, final FSkinProp icon, final String initialInput, final List<String> inputOptions, final boolean isNumeric) {
        final JsonObject d = new JsonObject();
        d.addProperty("message", (title == null || title.isEmpty() ? "" : title + ": ") + message);
        d.addProperty("initial", initialInput);
        d.addProperty("numeric", isNumeric);
        if (inputOptions != null && !inputOptions.isEmpty()) {
            d.add("options", options(inputOptions, null));
            final List<Integer> idx = indices(ask("choose", withRange(d, 1, 1)));
            return idx.isEmpty() ? null : inputOptions.get(idx.get(0));
        }
        final JsonElement e = ask("input", d);
        return e == null || e.isJsonNull() ? null : e.getAsString();
    }

    private static JsonObject withRange(final JsonObject d, final int min, final int max) {
        d.addProperty("min", min);
        d.addProperty("max", max);
        return d;
    }

    @Override
    public Map<CardView, Integer> assignCombatDamage(final CardView attacker, final List<CardView> blockers, final int damage, final GameEntityView defender, final boolean overrideOrder, final boolean maySkip) {
        final List<Object> targets = new ArrayList<>(blockers);
        if (defender != null) {
            targets.add(defender);
        }
        final JsonObject d = new JsonObject();
        d.addProperty("message", "Assign " + damage + " combat damage from " + attacker.getName());
        d.add("source", card(attacker));
        d.addProperty("amount", damage);
        d.add("options", options(targets, null));
        final JsonElement e = ask("assign", d);
        final Map<CardView, Integer> result = new LinkedHashMap<>();
        if (e != null && e.isJsonArray()) {
            final JsonArray a = e.getAsJsonArray();
            for (int i = 0; i < Math.min(a.size(), targets.size()); i++) {
                final int n = a.get(i).getAsInt();
                if (n > 0) {
                    // The defender (a player or planeswalker) is keyed by null.
                    result.put(i < blockers.size() ? blockers.get(i) : null, n);
                }
            }
        }
        if (result.isEmpty()) {
            return null; // Forge assigns it automatically.
        }
        return result;
    }

    @Override
    public Map<Object, Integer> assignGenericAmount(final CardView effectSource, final Map<Object, Integer> target, final int amount, final boolean atLeastOne, final String amountLabel) {
        final List<Object> keys = new ArrayList<>(target.keySet());
        final JsonObject d = new JsonObject();
        d.addProperty("message", "Assign " + amount + " " + (amountLabel == null ? "" : amountLabel));
        if (effectSource != null) {
            d.add("source", card(effectSource));
        }
        d.addProperty("amount", amount);
        d.addProperty("atLeastOne", atLeastOne);
        final JsonArray opts = new JsonArray();
        for (final Object k : keys) {
            opts.add(option(k, k instanceof Byte b ? forge.card.MagicColor.toLongString(b) : String.valueOf(k)));
        }
        d.add("options", opts);
        final JsonElement e = ask("assign", d);
        final Map<Object, Integer> result = new HashMap<>();
        if (e != null && e.isJsonArray()) {
            final JsonArray a = e.getAsJsonArray();
            for (int i = 0; i < Math.min(a.size(), keys.size()); i++) {
                result.put(keys.get(i), a.get(i).getAsInt());
            }
        } else {
            // Spread it evenly if there's no answer.
            int left = amount;
            for (int i = 0; i < keys.size(); i++) {
                final int n = i == keys.size() - 1 ? left : amount / keys.size();
                result.put(keys.get(i), n);
                left -= n;
            }
        }
        return result;
    }

    @Override
    public GameEntityView chooseSingleEntityForEffect(final String title, final List<? extends GameEntityView> optionList, final DelayedReveal delayedReveal, final boolean isOptional) {
        if (optionList == null || optionList.isEmpty()) {
            return null;
        }
        final List<GameEntityView> list = new ArrayList<>(optionList);
        final JsonObject d = new JsonObject();
        d.addProperty("message", title);
        d.addProperty("min", isOptional ? 0 : 1);
        d.addProperty("max", 1);
        d.add("options", options(list, null));
        revealed(d, delayedReveal);
        final List<GameEntityView> picked = pick(list, indices(ask("choose", d)));
        return picked.isEmpty() ? (isOptional ? null : list.get(0)) : picked.get(0);
    }

    @Override
    public List<GameEntityView> chooseEntitiesForEffect(final String title, final List<? extends GameEntityView> optionList, final int min, final int max, final DelayedReveal delayedReveal) {
        final List<GameEntityView> list = new ArrayList<>(optionList);
        final JsonObject d = new JsonObject();
        d.addProperty("message", title);
        d.addProperty("min", min);
        d.addProperty("max", max);
        d.add("options", options(list, null));
        revealed(d, delayedReveal);
        return pick(list, indices(ask("choose", d)));
    }

    private void revealed(final JsonObject d, final DelayedReveal reveal) {
        if (reveal != null && reveal.getCards() != null) {
            d.add("revealed", cards(reveal.getCards()));
        }
    }

    @Override
    public List<CardView> manipulateCardList(final String title, final Iterable<CardView> cards, final Iterable<CardView> manipulable, final boolean toTop, final boolean toBottom, final boolean toAnywhere) {
        final List<CardView> list = new ArrayList<>();
        cards.forEach(list::add);
        final JsonObject d = new JsonObject();
        d.addProperty("message", title);
        d.add("options", options(list, null));
        final List<Integer> idx = indices(ask("order", d));
        return idx.size() == list.size() ? pick(list, idx) : list;
    }

    @Override
    public List<PaperCard> sideboard(final CardPool sideboard, final CardPool main, final String message) {
        return main.toFlatList();
    }

    @Override
    public SpellAbilityView getAbilityToPlay(final CardView hostCard, final List<SpellAbilityView> abilities, final ITriggerEvent triggerEvent) {
        if (abilities.isEmpty()) {
            return null;
        }
        if (abilities.size() == 1) {
            return abilities.get(0);
        }
        final JsonObject d = new JsonObject();
        d.addProperty("message", "Which ability of " + hostCard.getName() + "?");
        d.add("card", card(hostCard));
        d.addProperty("min", 0);
        d.addProperty("max", 1);
        d.add("options", options(abilities, null));
        final List<SpellAbilityView> picked = pick(abilities, indices(ask("choose", d)));
        return picked.isEmpty() ? null : picked.get(0);
    }

    // ---- prompt, buttons and updates ----

    @Override
    public void showPromptMessage(final PlayerView playerView, final String message, final CardView card) {
        prompt = message == null ? "" : message;
        promptSeq.incrementAndGet();
        promptCard = card == null ? null : card.getId();
        dirty();
    }

    @Override
    public void updateButtons(final PlayerView owner, final String label1, final String label2, final boolean enable1, final boolean enable2, final boolean focus1) {
        okLabel = label1;
        cancelLabel = label2;
        okEnabled = enable1;
        cancelEnabled = enable2;
        dirty();
    }

    @Override
    public void message(final String message, final String title) {
        synchronized (messages) {
            messages.add((title == null || title.isEmpty() || "Forge".equals(title) ? "" : title + ": ") + message);
            while (messages.size() > 10) {
                messages.remove(0);
            }
        }
        final JsonObject o = base("message");
        o.addProperty("text", message);
        o.addProperty("title", title);
        Bridge.send(o);
        dirty();
    }

    @Override
    public void showErrorDialog(final String message, final String title) {
        message(message, title);
    }

    @Override
    public void setSelection(final Selection selection) {
        super.setSelection(selection);
        dirty();
    }

    @Override
    protected void updateCurrentPlayer(final PlayerView player) {
        dirty();
    }

    @Override
    public void openView(final TrackableCollection<PlayerView> myPlayers) {
        dirty();
    }

    @Override
    public void showCombat() {
        dirty();
    }

    @Override
    public void flashIncorrectAction() {
        final JsonObject o = base("message");
        o.addProperty("text", "You can't do that right now.");
        Bridge.send(o);
    }

    @Override
    public void alertUser() {
        dirty();
    }

    @Override
    public void finishGame() {
        dirty();
    }

    @Override
    public void afterGameEnd() {
        super.afterGameEnd();
        final GameView game = getGameView();
        final JsonObject o = new JsonObject();
        if (game != null) {
            o.addProperty("winner", game.getWinningPlayerName());
            o.addProperty("draw", game.getOutcome() != null && game.getOutcome().isDraw());
            o.addProperty("turns", game.getTurn());
        }
        over = o;
        final JsonObject msg = base("over");
        msg.add("result", o);
        Bridge.send(msg);
        dirty();
    }

    @Override
    public void setPanelSelection(final CardView hostCard) {}

    @Override
    public void setCard(final CardView card) {}

    @Override
    public void setPlayerAvatar(final LobbyPlayer player, final IHasIcon ihi) {}

    @Override
    public boolean isUiSetToSkipPhase(final PlayerView playerTurn, final PhaseType phase) {
        final boolean mine = getCurrentPlayer() != null && playerTurn != null && playerTurn.getId() == getCurrentPlayer().getId();
        return !(mine ? ownStops : opponentStops).contains(phase);
    }

    @Override
    public void handleGameEvent(final GameEvent event) {
        super.handleGameEvent(event);
        dirty();
    }

    @Override
    public void updatePhase(final boolean saveState) {
        dirty();
    }

    @Override
    public void updateTurn(final PlayerView player) {
        dirty();
    }

    @Override
    public void updateStack() {
        dirty();
    }

    @Override
    public void updateZones(final Iterable<forge.player.PlayerZoneUpdate> zonesToUpdate) {
        dirty();
    }

    @Override
    public void updateCards(final Iterable<CardView> cards) {
        dirty();
    }

    @Override
    public void updateManaPool(final Iterable<PlayerView> manaPoolUpdate) {
        dirty();
    }

    @Override
    public void updateLives(final Iterable<PlayerView> livesUpdate) {
        dirty();
    }

    @Override
    public void refreshField() {
        dirty();
    }

    // ---- actions from Commander Lab ----

    private static final ITriggerEvent CLICK = new ITriggerEvent() {
        @Override
        public int getButton() {
            return 1;
        }

        @Override
        public int getX() {
            return 0;
        }

        @Override
        public int getY() {
            return 0;
        }
    };

    void act(final JsonObject cmd) {
        final IGameController controller = getGameController();
        if (controller == null) {
            Bridge.error("The game hasn't started for seat " + seat);
            return;
        }
        final String kind = cmd.get("kind").getAsString();
        final int id = cmd.has("id") && !cmd.get("id").isJsonNull() ? cmd.get("id").getAsInt() : -1;
        final GameView game = getGameView();
        switch (kind) {
            case "ok" -> controller.selectButtonOk();
            case "cancel" -> controller.selectButtonCancel();
            case "undo" -> controller.undoLastAction();
            case "concede" -> controller.concede();
            case "alpha" -> controller.alphaStrike();
            case "card" -> {
                final CardView c = findCard(game, id);
                if (c != null) {
                    controller.selectCard(c, null, CLICK);
                }
            }
            case "player" -> {
                for (final PlayerView p : game.getPlayers()) {
                    if (p.getId() == id) {
                        controller.selectPlayer(p, CLICK);
                    }
                }
            }
            case "stack" -> {
                for (final StackItemView s : game.getStack()) {
                    if (s.getId() == id) {
                        pickStackItem(s);
                    }
                }
            }
            case "mana" -> controller.useMana((byte) id);
            default -> Bridge.error("Unknown action " + kind);
        }
    }

    private static CardView findCard(final GameView game, final int id) {
        for (final PlayerView p : game.getPlayers()) {
            for (final ZoneType z : List.of(ZoneType.Battlefield, ZoneType.Hand, ZoneType.Graveyard, ZoneType.Exile, ZoneType.Command, ZoneType.Library)) {
                final Collection<CardView> cards = zone(p, z);
                if (cards == null) {
                    continue;
                }
                for (final CardView c : cards) {
                    if (c.getId() == id) {
                        return c;
                    }
                }
            }
        }
        if (game.getStack() != null) {
            for (final StackItemView s : game.getStack()) {
                if (s.getSourceCard() != null && s.getSourceCard().getId() == id) {
                    return s.getSourceCard();
                }
            }
        }
        return null;
    }

    private static Collection<CardView> zone(final PlayerView p, final ZoneType z) {
        final Iterable<CardView> cards = switch (z) {
            case Battlefield -> p.getBattlefield();
            case Hand -> p.getHand();
            case Graveyard -> p.getGraveyard();
            case Exile -> p.getExile();
            case Command -> p.getCommand();
            case Library -> p.getLibrary();
            default -> null;
        };
        if (cards == null) {
            return null;
        }
        final List<CardView> list = new ArrayList<>();
        cards.forEach(list::add);
        return list;
    }

    void setStops(final JsonObject cmd) {
        ownStops = phases(cmd.getAsJsonArray("phases"));
        opponentStops = phases(cmd.getAsJsonArray("opponents"));
    }

    private static Set<PhaseType> phases(final JsonArray a) {
        final Set<PhaseType> set = EnumSet.noneOf(PhaseType.class);
        if (a != null) {
            for (final JsonElement e : a) {
                set.add(PhaseType.valueOf(e.getAsString()));
            }
        }
        return set;
    }
}
