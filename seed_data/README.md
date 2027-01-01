# Seed Data

What a new database starts with. `damsels-admin setup` loads it; see
[Setting up](../../damsels-pingora/README.md#setting-up). Afterwards, change the
catalogue on the admin page.

| File | Contents |
|------|----------|
| `activities_and_equipment.json` | 16 categories (8 of them adult), 138 activities and skills, 76 prerequisites, 57 pieces of equipment |
| `users_and_players.json` | Demo users with their players. Their passwords are public |

`setup` skips the Admin user in `users_and_players.json`, because its password is
public too. Create your own with `damsels-admin create-admin`.

The older `seed_activities.sh`, `seed_activities.js` and `seed_users.sh` no longer
work: they call reducers that do not exist any more.
