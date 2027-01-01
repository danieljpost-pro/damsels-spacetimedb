# Seed Data

What a new database starts with. `damsels-admin setup` loads it; see
[Setting up](../../damsels-pingora/README.md#setting-up). Afterwards, change the
catalogue on the admin page.

| File | Contents |
|------|----------|
| `activities_and_equipment.json` | 16 categories (8 of them adult), 138 activities and skills, 76 prerequisites, 57 pieces of equipment |
| `users_and_players.json` | Demo users with their players. Their passwords are public |

`chores/` holds the same for the Chores site:

| File | Contents |
|------|----------|
| `activities_and_equipment.json` | 9 categories, 40 chores, 9 rewards, 11 prerequisites, 17 pieces of equipment |
| `users_and_players.json` | `dad`, `boy`, `girl`, `kid` and `kid2`, all with the public password `test123` |
| `settings.json` | The roles, how many seconds XP lasts, and the ids of the users who are parents. Without this file, a game plays like Damsels |

`setup` skips the Admin user in `users_and_players.json`, because its password is
public too. Create your own with `damsels-admin create-admin`.

The older `seed_activities.sh`, `seed_activities.js` and `seed_users.sh` no longer
work: they call reducers that do not exist any more.
