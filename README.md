# Damsels - SpacetimeDB Game Backend

A session-based, real-time multiplayer game backend built with Rust and [SpacetimeDB](https://spacetimedb.com/). Features a User/Player authentication model, room-based sessions, and an Activity Tree progression system.

## Architecture Overview

```
┌─────────────────────────────────────────────────────────────────────────────┐
│                         SpacetimeDB Module                                  │
├─────────────────────────────────────────────────────────────────────────────┤
│                                                                             │
│  ┌─────────────────────────────────────────────────────────────────────┐   │
│  │                           REDUCERS                                   │   │
│  │  (Client-callable functions that modify state)                       │   │
│  ├─────────────────────────────────────────────────────────────────────┤   │
│  │                                                                      │   │
│  │  auth.rs           player.rs          room.rs         activity.rs   │   │
│  │  ─────────         ──────────         ────────        ────────────  │   │
│  │  • register_user   • create_room      • revoke_       • initialize_ │   │
│  │  • login_user      • join_room          invitation      unlocked_   │   │
│  │  • logout_user     • leave_room                         activities  │   │
│  │  • create_player   • change_role                      • acknowledge │   │
│  │  • delete_player   • create_room_                       _new_       │   │
│  │  • rename_player     invitation                         activities  │   │
│  │                    • close_room                                     │   │
│  │                    • accept_                                        │   │
│  │                      invitation                                     │   │
│  └─────────────────────────────────────────────────────────────────────┘   │
│                                    │                                        │
│                                    ▼                                        │
│  ┌─────────────────────────────────────────────────────────────────────┐   │
│  │                            MODELS                                    │   │
│  │  (Database tables; clients read most of them through views)          │   │
│  ├─────────────────────────────────────────────────────────────────────┤   │
│  │                                                                      │   │
│  │  ┌──────────────┐  ┌──────────────┐  ┌──────────────────────────┐  │   │
│  │  │    User      │  │    Player    │  │         Room             │  │   │
│  │  │ ──────────── │  │ ──────────── │  │ ──────────────────────── │  │   │
│  │  │ • identity   │◀─│ • user_id    │  │ • code (5-char)          │  │   │
│  │  │ • username   │  │ • username   │─▶│ • owner_id               │  │   │
│  │  │ • password   │  │ • xp         │  │ • is_open                │  │   │
│  │  │   _hash      │  │              │  │                          │  │   │
│  │  │ • role       │  │              │  │ RoomMember               │  │   │
│  │  └──────────────┘  └──────────────┘  │ • player_id, role        │  │   │
│  │                                      │                          │  │   │
│  │                                      │ RoomInvitation           │  │   │
│  │                                      │ • token, status          │  │   │
│  │                                      └──────────────────────────┘  │   │
│  │                                                                      │   │
│  │  ┌──────────────────────────────────────────────────────────────┐   │   │
│  │  │                    Activity System                            │   │   │
│  │  │ ────────────────────────────────────────────────────────────  │   │   │
│  │  │                                                               │   │   │
│  │  │  ActivityCategory ──▶ Activity ──▶ PlayerActivity            │   │   │
│  │  │  (e.g. "Bondage")    (e.g. "Basic   (player's progress)      │   │   │
│  │  │                       Rope Work")                             │   │   │
│  │  │                           │                                   │   │   │
│  │  │                           ├── ActivityPrerequisite            │   │   │
│  │  │                           │   (skill dependencies)            │   │   │
│  │  │                           │                                   │   │   │
│  │  │                           └── ActivityEquipment               │   │   │
│  │  │                               (required items)                │   │   │
│  │  │                                                               │   │   │
│  │  │  PlayerUnlockedActivity ─── Denormalized view of available   │   │   │
│  │  │                             activities for efficient queries  │   │   │
│  │  └──────────────────────────────────────────────────────────────┘   │   │
│  │                                                                      │   │
│  └─────────────────────────────────────────────────────────────────────┘   │
│                                                                             │
└─────────────────────────────────────────────────────────────────────────────┘
```

## Data Model

### Authentication Model

```
User (Account)                  Player (Identity)
┌─────────────────┐            ┌─────────────────┐
│ id: u64         │            │ id: u64         │
│ identity: bytes │◀───────────│ user_id: u64    │
│ username: str   │   1:many   │ username: str   │
│ password_hash   │            │ xp: u32         │
│ role: UserRole  │            │ created_at      │
│ last_seen       │            └─────────────────┘
└─────────────────┘
       │                              │
       ▼                              ▼
UserCategoryPreference       PlayerCategoryPreference
┌─────────────────┐          ┌─────────────────┐
│ id: u64         │          │ id: u64         │
│ user_id: u64    │          │ player_id: u64  │
│ category_id: u64│          │ category_id: u64│
└─────────────────┘          └─────────────────┘
```

- A **User** is an authenticated account (login credentials)
- A **Player** is a game identity belonging to a User
- One User can have multiple Player identities
- Each Player has independent XP and activity progress
- **Category Preferences**: Users and Players can select which activity categories they're interested in

### Room Model

```
Room                           RoomMember                    RoomInvitation
┌─────────────────┐           ┌─────────────────┐           ┌─────────────────┐
│ id: u64         │           │ id: u64         │           │ id: u64         │
│ code: str (5)   │◀──────────│ room_id: u64    │           │ room_id: u64    │
│ name: str       │           │ player_id: u64  │           │ token: str (16) │
│ owner_id: u64   │           │ role: PlayerRole│           │ created_by: u64 │
│ is_open: bool   │           │ joined_at       │           │ for_username?   │
│ created_at      │           └─────────────────┘           │ status          │
└─────────────────┘                                         │ accepted_by?    │
                                                            └─────────────────┘

PlayerRole = Top | Bottom | Observer | Photographer | Parent | Child
```

### Adult Mode

A category can be marked `adult`. Adult categories and their activities are only
sent to people on domains that have adult mode on (the `site` table). Domains that
are not listed have it off.

- The proxy signs which domain a browser is on, and `start_session` checks that.
  Without a valid signature a session counts as not adult.
- Someone with several tabs open gets adult content only if every tab is on an
  adult domain.
- One person on another domain hides adult activities for the whole room, like any
  other preference. Turning adult mode off cancels adult activities under way.

### Activity Progression System

```
ActivityCategory              Activity                      PlayerActivity
┌─────────────────┐          ┌─────────────────┐           ┌─────────────────┐
│ id: u64         │          │ id: u64         │           │ id: u64         │
│ name: str       │◀─────────│ category_id     │◀──────────│ activity_id     │
│ description     │          │ kind: Skill|Act │           │ player_id       │
│ display_order   │          │ name: str       │           │ status          │
└─────────────────┘          │ description     │           │ completed_at?   │
                             │ instructions    │           │ completed_by?   │
                             │ video_url?      │           │ vouched: bool   │
                             │ xp_required     │           └─────────────────┘
                             │ xp_reward       │
                             └─────────────────┘
                                    │
                                    │
        ┌───────────────────────────┴────────────────────────┐
        │                                                    │
ActivityPrerequisite                              ActivityEquipment
┌─────────────────┐                              ┌─────────────────┐
│ activity_id     │                              │ activity_id     │
│ prerequisite_id │ (another Activity)           │ equipment_id    │
│ vouch_count     │                              │ notes?          │
└─────────────────┘                              └─────────────────┘
```

### Two Games, One Module

The same module runs Damsels and Chores, each in its own database. The table
`game_settings` makes the difference. It is empty in Damsels, which means the four
original roles and XP that lasts for ever. Chores has one row, from
`seed_data/chores/settings.json`:

| | Damsels | Chores |
|---|---|---|
| Roles | Top, Bottom, Observer, Photographer | Parent, Child |
| Who completes an activity or vouches | Anyone in the room | Only a Parent in the room |
| XP | Lasts for ever | Expires, after 24 hours unless an admin changes it |
| Doing an activity again | Earns nothing | Earns XP again once the earlier XP has expired |

- **Parents**: only accounts in `parent_account` can take the role. An admin decides
  who is one. Parents earn no XP and do not limit what the room can do.
- **Expiry**: each completion adds an `xp_grant` that the database runs at its end
  (`expire_xp`). It takes the XP away and makes the activity available again.
  Activities that need more XP than the player has left are locked again. What a
  finished activity unlocked as a prerequisite stays unlocked.
- **Rewards** are ordinary activities with `xp_required` above 0 and `xp_reward` 0.
  They do not use XP up.
- **Several children in a room** share what they do: everyone must have the activity
  unlocked, and everyone earns its XP.

New roles must be added at the end of `PlayerRole`, as the database stores their
position. Publishing such a change disconnects everyone once; see
[Publishing](../damsels-pingora/README.md#publishing-new-game-code).

## Reducer API Reference

### Authentication (`auth.rs`)

| Reducer | Arguments | Description |
|---------|-----------|-------------|
| `register_user` | `username, password_hash, expires, signature` | Create new user account |
| `login_user` | `user_id, expires, signature` | Sign this identity in as a user |
| `logout_user` | - | Update last_seen timestamp |
| `create_player` | `player_name` | Create new player identity |
| `delete_player` | `player_id` | Delete player (if not in room) |
| `rename_player` | `player_id, new_name` | Change player display name |

Passwords never reach this module, because the database logs every call. The admin
service (`damsels-admin` in [damsels-pingora](../damsels-pingora/)) checks them and
signs a statement that these reducers accept (`src/signed.rs`).

### Room Operations (`player.rs`)

| Reducer | Arguments | Description |
|---------|-----------|-------------|
| `create_room` | `player_id, room_name, role` | Create room and join as owner |
| `join_room` | `player_id, room_code, role` | Join existing room by code |
| `accept_invitation` | `player_id, token, role` | Join room via invitation |
| `leave_room` | `player_id, room_id` | Leave a room. If the owner leaves, the longest-present member takes over |
| `change_role` | `player_id, room_id, role` | Change role in room |
| `create_room_invitation` | `player_id, room_id, for_username?` | Create invitation token |
| `close_room` | `player_id, room_id` | Close room and remove everyone (owner only) |

### Room Management (`room.rs`)

| Reducer | Arguments | Description |
|---------|-----------|-------------|
| `revoke_room_invitation` | `player_id, invitation_id` | Revoke active invitation |

### Activity System (`activity.rs`)

| Reducer | Arguments | Description |
|---------|-----------|-------------|
| `initialize_unlocked_activities` | `player_id` | Populate unlocked activities table |
| `acknowledge_new_activities` | `player_id` | Mark new activities as seen |
| `rate_activity` | `player_id, activity_id, rating` | Rate a completed activity (1-5 stars) |

### Parents (`family.rs`)

Only for a Parent in the room.

| Reducer | Arguments | Description |
|---------|-----------|-------------|
| `set_room_timer` | `player_id, room_id, seconds` | Start a countdown that everyone in the room sees, or replace it |
| `clear_room_timer` | `player_id, room_id` | Stop it. Completing or cancelling the activity does too |
| `set_room_dice` | `player_id, room_id, enabled` | Turn "Choose For Me" on or off for the children. It starts on, and a parent can always roll |
| `reject_done` | `player_id, room_activity_id, child_player_id` | "Not yet": send a child who said they were done back to the activity |

A child doing an activity calls `claim_done` with `player_id, room_activity_id` to tell the
parents in the room. It gives no XP; a parent still completes the activity.

### Category Preferences (`preferences.rs`)

Users and Players can specify which activity categories they're interested in. When no preferences are set, categories with ID < 100 are assumed as defaults (non-adult content).

| Reducer | Arguments | Description |
|---------|-----------|-------------|
| `init_user_preferences` | - | Initialize user with default categories (ID < 100) |
| `add_user_category_preference` | `category_id` | Add a category to user preferences |
| `remove_user_category_preference` | `category_id` | Remove a category from user preferences |
| `set_user_category_preferences` | `category_ids[]` | Bulk set all user preferences |
| `add_player_category_preference` | `player_id, category_id` | Add a category to player preferences |
| `remove_player_category_preference` | `player_id, category_id` | Remove a category from player preferences |
| `set_player_category_preferences` | `player_id, category_ids[]` | Bulk set all player preferences |

**Preference Inheritance**: When a new Player is created, they inherit the User's category preferences. If the User has no preferences set, the Player receives default categories (ID < 100).

**Room Filtering**: Activities available in a room are determined by the intersection of all room members' preferences and unlocked activities:
- **Unlocked Activities**: An activity is available if it is new to at least one member and every other member has unlocked or completed it
- **Category Preferences**: Only activities whose categories are in ALL members' preferences are shown
- **Not Wanted**: Activities marked "not wanted" by ANY member are excluded
- **Real-time Updates**: The available activities list updates automatically when members join/leave or change preferences

### Room Activity Flow (`room_activity.rs`)

Handles the lifecycle of activities within a room session:

```
┌──────────────┐     ┌──────────────┐     ┌──────────────┐     ┌──────────────┐
│   Lobby      │────▶│   Viewing    │────▶│  InProgress  │────▶│  Completed   │
│              │     │              │     │              │     │              │
│ select or    │     │ "Do This     │     │ "Complete    │     │ XP awarded,  │
│ random pick  │     │  Activity"   │     │  Activity"   │     │ record kept  │
└──────────────┘     └──────────────┘     └──────────────┘     └──────────────┘
                            │                    │
                            │    "Go Back" /     │
                            │     Cancel         │
                            ▼                    ▼
                     ┌──────────────────────────────────────┐
                     │   DELETED (no record preserved)      │
                     └──────────────────────────────────────┘
```

**Cancellation Policy**: When an activity is cancelled (either from Viewing or InProgress), all records are deleted. No trace of the cancelled activity is preserved - it's as if it never happened.

| Reducer | Arguments | Description |
|---------|-----------|-------------|
| `select_room_activity` | `player_id, room_id, activity_id` | Select an activity to view in detail |
| `random_room_activity` | `player_id, room_id` | Weighted random selection (favors highly-rated) |
| `start_room_activity` | `player_id, room_id` | Start the viewed activity (records participants) |
| `complete_room_activity` | `player_id, room_id` | Complete activity, award XP to participants still in the room |
| `return_to_lobby` | `player_id, room_id` | Take the whole room from the completion screen back to the lobby |
| `cancel_room_activity` | `player_id, room_id` | Cancel and return to lobby |
| `get_room_activity_state` | `player_id, room_id` | Debug: log current activity state |
| `mark_activity_not_wanted` | `player_id, activity_id` | Mark activity as "not wanted" |
| `unmark_activity_not_wanted` | `player_id, activity_id` | Remove activity from not-wanted list |

**Participant Recording**: When an activity starts, all room members are recorded as `ActivityParticipant` with their current role. On completion, each participant earns the activity's XP reward. Repeating an activity earns nothing while the XP from the last time still counts.

### "Not Wanted" Activities

Players can mark activities as "not wanted" to hide them from their rooms:

```
PlayerNotWantedActivity
┌─────────────────┐
│ id: u64         │
│ player_id: u64  │  ───▶ Activities marked by this player won't appear
│ activity_id: u64│       in any room where they are a member
│ created_at      │
└─────────────────┘
```

**Filtering Rules**:
- When selecting or randomly choosing activities, any activity marked as "not wanted" by ANY room member is excluded
- This creates a collaborative filtering effect where each player's preferences are respected
- Players can remove activities from their not-wanted list via `unmark_activity_not_wanted`

### Activity Ratings

Players can rate completed activities on a scale of 1-5 stars. Ratings influence future random activity selections:

```
Rating Weight System
─────────────────────
★☆☆☆☆ (1) → Weight: 100  (20% of max)
★★☆☆☆ (2) → Weight: 200  (40% of max)
★★★☆☆ (3) → Weight: 300  (60% of max) ← Default for unrated
★★★★☆ (4) → Weight: 400  (80% of max)
★★★★★ (5) → Weight: 500  (100% of max)
```

When `random_room_activity` is called:
1. Collect all unlocked activities for the triggering player
2. Calculate average rating for each activity from ALL room members
3. Use weighted random selection (higher ratings = higher chance)
4. Unrated activities receive a default weight of 3 stars

This creates a collaborative filtering effect where the group's preferences influence random selections.

### Admin Reducers (`admin.rs`)

Used by the admin page. They need a signed-in user with the Admin role, and every
change is recorded in `admin_log`.

| Reducers | Description |
|---------|-------------|
| `admin_create_category`, `admin_update_category`, `admin_order_categories`, `admin_delete_category` | Categories. Only empty ones can be deleted |
| `admin_create_activity`, `admin_update_activity`, `admin_delete_activity` | Activities and skills, including the video link |
| `admin_add_prerequisite`, `admin_remove_prerequisite` | What must be done first. Circles are refused |
| `admin_create_equipment`, `admin_update_equipment`, `admin_delete_equipment` | Equipment |
| `admin_add_activity_equipment`, `admin_remove_activity_equipment` | Equipment of an activity |
| `admin_set_role`, `admin_set_suspended` | Users. The last admin is protected |
| `admin_set_parent` | Who may enter as Parent. Taking it away makes them a Child at once |
| `admin_set_xp_lifetime` | How long XP lasts, for later completions. Only where `game_settings` has a row |
| `admin_close_room` | Send everyone out of a room |
| `admin_set_site`, `admin_delete_site` | Adult mode per domain |

`owner_*` (`admin.rs`) and `seed_*` (`seed.rs`) need the identity that published the
database. Only the admin service has it, and the proxy does not pass these calls on.

## Project Structure

```
damsels-spacetimedb/
├── Cargo.toml              # Dependencies
├── seed_data/
│   ├── activities_and_equipment.json  # Starting activities
│   ├── users_and_players.json         # Demo users
│   └── chores/                        # The same for Chores, and its settings
└── src/
    ├── lib.rs              # Module entry point
    ├── admin.rs            # Reducers behind the admin page
    ├── rules.rs            # Who may see and do which activities
    ├── seed.rs             # Starting data
    ├── signed.rs           # Checks statements signed by the admin service and proxy
    ├── views.rs            # What clients can read
    ├── utils.rs            # Helper functions
    ├── models/
    │   ├── mod.rs          # Model exports
    │   ├── enums.rs        # Enum definitions
    │   ├── user.rs         # User table
    │   ├── admin.rs        # Sites, suspensions, change history, counters
    │   ├── family.rs       # Game settings, parents, expiring XP, timer, dice switch
    │   ├── player.rs       # Player table
    │   ├── room.rs         # Room, RoomMember, RoomInvitation
    │   ├── activity.rs     # Activity, Category, Prerequisite
    │   ├── equipment.rs    # Equipment, ActivityEquipment
    │   ├── player_activity.rs  # PlayerActivity, PlayerUnlockedActivity
    │   ├── player_history.rs   # Historical records
    │   └── room_activity.rs    # RoomActivity, ActivityParticipant
    └── reducers/
        ├── mod.rs          # Reducer exports
        ├── auth.rs         # User/Player authentication
        ├── player.rs       # Room operations
        ├── room.rs         # Additional room management
        ├── activity.rs     # Activity system
        ├── family.rs       # Parents, expiring XP, timer, dice switch, "I'm done!"
        ├── room_activity.rs # Room activity selection & completion
        ├── preferences.rs  # Category preference management
        └── lifecycle.rs    # Connection lifecycle
```

## Prerequisites

- [Rust](https://rustup.rs/) (stable)
- [SpacetimeDB CLI](https://spacetimedb.com/install)

## Quick Start

### Install SpacetimeDB CLI

```bash
curl -sSf https://install.spacetimedb.com | sh
```

### Build the Module

```bash
cargo build --release --target wasm32-unknown-unknown
```

### Create and Run the Database

`damsels-admin` runs the database, publishes the module and loads `seed_data/`.
See [Setting up](../damsels-pingora/README.md#setting-up).

### Test

```bash
cargo test --lib
```

## Client Subscriptions

Tables holding personal data are private. Clients subscribe to views, which
return only the caller's own data and that of people in their rooms
(`src/views.rs`):

```sql
-- The general catalogue, the same for everyone
SELECT * FROM general_category
SELECT * FROM general_activity
-- The adult catalogue, empty unless the caller is on an adult domain
SELECT * FROM adult_category
SELECT * FROM adult_activity
-- The caller's own data
SELECT * FROM my_user
SELECT * FROM my_user_category_preference
SELECT * FROM my_player_activity
SELECT * FROM my_unlocked_activity
SELECT * FROM my_room_invitation          -- rooms they own
SELECT * FROM my_open_room                -- open rooms they have been in, to go back to
SELECT * FROM my_parent_account           -- a row if they may enter as Parent
-- Shared with people in the same room
SELECT * FROM visible_player
SELECT * FROM visible_player_category_preference
SELECT * FROM visible_not_wanted_activity
SELECT * FROM visible_room
SELECT * FROM visible_room_member
SELECT * FROM visible_room_activity
SELECT * FROM visible_activity_participant
SELECT * FROM visible_room_timer
SELECT * FROM visible_room_without_dice
SELECT * FROM visible_done_claim          -- who says their activity is done
SELECT * FROM room_available_activity     -- what the whole room can do
```

The `admin_*` views serve the admin page and are empty for everyone else.

Call `start_session` with the signed domain from the proxy's `/site` over the
WebSocket before subscribing. Room seats are given
up when a user's last session closes, and joining a room requires a session.

## Security Notes

- **Passwords**: Hashed with Argon2id by the admin service. This module only stores the result
- **Identity Binding**: User identity is tied to SpacetimeDB connection identity
- **Authorization**: All reducers validate player ownership before operations

## Future Features

- [ ] Aggregate Activity ratings so future Players can sort Activities by Ratings
- [ ] Display of activities the Player marked as Not Wanted, with ability to remove items from the list

## Related Layers

- **[damsels-assets](../damsels-assets/)** — Frontend UI (Zola + JavaScript)
- **[damsels-pingora](../damsels-pingora/)** — Reverse proxy (Pingora)
