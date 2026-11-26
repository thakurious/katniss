# Properties

The label/value grid at the top of a detail: what an item is, at a glance.

**Provide:** items [{label, value (inline), tone?, note?, tag?}] (12 at most). Value may be text, a tag, a date, a link or several tags.

- Two columns: labels 96–128 px (`label`, `text-secondary`), values `body` `text`. Values **wrap**; they never elide.
- `note` follows the value in 12 px `text-secondary` ("4 h today", "4 days overdue").
- Row gap 8 px. A `divider` separates Properties from the prose below.
- Order by what the person decides with: status and due first, provenance (From, Created) last.
