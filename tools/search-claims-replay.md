# Search-claim replay, 2 December 2026

The goal is to price perfumes no shop list carries while keeping fetched shop records authoritative.

This replay uses the six saved real gateway responses in `live/run1`, the saved catalog, and the later plain-client page diagnosis in `build/diagnose-run1-fetch.txt`. It makes no network requests. The diagnosis supplies page readability, not the gateway snippets. The earlier live run used the previous page client, so its aggregate unread counts differ from the later diagnosis.

All six saved model answers have only `pages`. None has `offers`. Measured observed claim offers are therefore zero for all six perfumes. The new prompt has not been run live.

`search-claims-run1.json` records a manual review of all 43 nominated pages. Each URL has the diagnosed reading and hypothetical `[ml, price, currency]` tuples. Tuples use bottle amounts shown in that URL's saved snippet, including explicit variant rows. They exclude delivery thresholds, unit prices, recommended prices and other products. Binding the size and price is a manual inference. The runtime rule checks the claimed number and title, not that binding.

Run from the repository after `npm run build`.

```sh
node tools/replay-search-claims.cjs <run-directory> <catalog.jsonl> tools/search-claims-run1.json <scratch-directory> > replay.jsonl
```

The script imports the actual discovery boundary, claim rule, catalog matcher and price aggregation. It checks annotation coverage against the saved nominations. Its JSON lines retain every reviewed URL and identity refusal, accepted offers, and size medians. `observedClaimOffers` applies the rule to saved claims. `inferred` applies it to the manually supplied tuples. The scratch directory holds a replay-only SQLite catalog.

| Perfume | Nominated pages, measured | Unread pages, diagnosed (a 404 is not unread) | Unread pages with a reviewed price and size | Hypothetical claims | Offers kept, inferred |
| --- | ---: | ---: | ---: | ---: | ---: |
| Armani Code Profumo | 6 | 1 | 0 | 0 | 0 |
| La Nuit de L'Homme Bleu Electrique | 6 | 3 | 1 | 1 | 0 |
| Gray Ash | 7 | 0 | 0 | 0 | 0 |
| Bleu de Chanel EdP | 12 | 12 | 10 | 22 | 4 |
| N°06 Elegantly Tokyo | 12 | 12 | 11 | 11 | 0 |
| APOM Homme | 0 | 0 | 0 | 0 | 0 |

The single unread Armani page has size but no bottle price. Bleu Electrique has a 100 ml, EUR 105 airport-shop candidate. Its title fails the existing fragrance identity rule, and one shop would not establish agreement anyway. Its other unread pages have no usable price-and-size pair.

Gray Ash keeps nothing. Its two pages with a price in the snippet (EUR 20.29 on parfum-zentrum.de, EUR 25.95 on parfumsetmoi.fr) both answered 404: the shop says the page is gone, so the model's word for them does not count. They are also one retailer: both addresses carry the product id `z903408`, and the rule counts them once. Every other page that answered says the perfume is out of stock.

Bleu de Chanel would keep 50 ml at EUR 70.86 from flaconi.de and EUR 83.20 from iciparisxl.be, with median EUR 77.03. It would keep 100 ml at EUR 148 from chanel.com and EUR 159 from sephora.fr, with median EUR 153.50. Chanel's country pages count as one shop. The 100 ml ICI price falls outside the group's median band. No two 150 ml shops agree with that group's median. Douglas and El Corte Ingles have no usable price-and-size pair in their nominated snippets.

Zara has eleven nominated snippets with usable EUR bottle prices and sizes, but all twelve pages belong to zara.com. No size has two independent shops. The Polish result does not provide a usable EUR price. APOM Homme has no nominated page.

These six cases infer coverage for one perfume, Bleu de Chanel, with four accepted offers and two priced sizes. They do not measure live model compliance, fresh shop prices, availability, authenticity, seller restrictions, or US coverage. Distinct registrable domains can still share an owner or shop template.
