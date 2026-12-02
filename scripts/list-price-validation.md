# Shop-list price validation, API 2.10.2

The goal is dependable sample prices for scent.day. This record distinguishes saved-data measurements from product-identity inferences.

## Reproduce the measurements

Run Node 22 and build the code. Run the offline script against the saved directory, which contains `eu-pages/*.html` and `us/us-offers.json`.

```sh
npm run build
DATABASE_PATH=:memory: NODE_ENV=test LOG_LEVEL=error node scripts/audit-list-prices.cjs /path/to/saved
```

Pass another build directory as the second argument to compare revisions. The baseline below is `edf7e38`. No third-party pages are committed. The script makes no requests. The saved US records have no shop addresses, so their product identity cannot be checked again. EU identity uses the stored catalog name where available and the concentration in the page title. The original reproduction script uses file names without concentrations, so its EU group count differs.

Measured. There are 117 market lists, 93 with offers, 949 offers before product filtering, and 927 afterward. The 880 shop-size groups include 482 EU groups and 398 US groups. All 46 EU pages have matching photos, including the 16 nonempty pages with fewer than three readable shop addresses.

## Wrong size labels

Measured. The existing inverted-price rule retains a 1 ml size at EUR 165 for both Delina and Layton. The saved cards print 1 ml at EUR 165 and 225, with EUR 165,000 and 225,000 per litre. Other cards price bottles and travel sets in that range.

Inferred. Those two sizes are mislabeled products, not usable sample quotes. The affiliate addresses do not establish exactly which product each card represents.

Measured. These alternatives were evaluated across all saved lists before selection.

| Candidate beyond the existing size filter | Additional sizes removed | Reason rejected or selected |
| --- | ---: | --- |
| At least the cheapest price of any size at least three times larger | 6 | Also removes Barénia 30 ml and Baccarat Rouge 540 11 ml, among others. |
| At least the median price of any size at least three times larger | 4 | Also removes Terre d'Hermès 30 ml and Grand Soir 11 ml. |
| Same median comparison, only against sizes more shops list | 2 | Removes Layton 1 ml and Grand Soir 11 ml, but misses Delina 1 ml. |
| Above the highest larger-size price, at least three times larger and more shops | 0 | Misses both faults. |
| Compare directly with larger prices scaled by the existing exponents, more shops only | 24 | Removes real samples and travel sizes, including Dior Homme Intense 1 ml and Naxos 2 ml. |
| Above twice the leave-one-out estimate | 4 | Also removes Grand Soir 11 ml and US Baccarat Rouge 540 11 ml. |
| Above three times the leave-one-out estimate | 2 | Same two false sizes as the selected rule. |
| Above five times the leave-one-out estimate | 2 | Selected. Leaves a margin above the largest other ratio. |

Measured. The leave-one-out ratios descend from Layton 1 ml at 24.0538, to Delina 1 ml at 15.5940, to Grand Soir 11 ml at 2.7213, then US Baccarat Rouge 540 11 ml at 2.3075. The cutoff of five lies in this gap. It removes only the two false sizes from the 224 sizes the baseline accepts. Every size removed by the selected rule was inspected in its saved cards. The filter makes one pass after the existing inverted-price filter.

Measured. With only this fix, the original reproduction changes the 2 ml estimates from EUR 27.77 to 18.45 for Delina and from EUR 19.84 to 12.03 for Layton. Legitimate samples, expensive travel sizes, and a size with no comparison remain in the regression cases.

## Conflicting prices from one shop

Measured. Across both markets, 32 of 880 groups have several distinct prices. Sixteen differ by more than 20 percent. The original filename-only EU reproduction has 12 such groups out of 491, with ten more than 20 percent apart.

Measured. The alternatives have these effects before size filtering.

| Selection | Groups choosing a different price from the lowest | Size medians changed | Sizes with no direct quote |
| --- | ---: | ---: | ---: |
| Lowest | 0 | 0 | 0 |
| Highest | 32 | 14 | 0 |
| Nearest median of other shops with one distinct price | 19 | 7 | 0 |
| Nearest median of all other shops' distinct prices | 20 | 7 | 0 |
| Nearest median including the shop's own prices | 21 | 8 | 0 |
| Exclude conflicting shop-size groups | 32 omitted | 14 | 5 |

Measured. The nearest-price alternatives select EUR 295 from scentamor's Delina 75 ml group. That saved address names Delina Exklusif. The EUR 270 address names Delina. Highest also selects the Exklusif. Lowest selects EUR 165 from Delina 30 ml groups whose EUR 180 quote matches the ordinary bottle cards. The saved cards distinguish travel sets at EUR 165 and 225. Price proximity alone cannot identify the product reliably.

Inferred. Excluding a conflicting group avoids assigning product identity from its amount. This sacrifices coverage even when some quotes may be legitimate. Identical repeated cards count once, and a conflict is independent of card order and repetition count. A shop can still contribute another unambiguous size.

Measured. The five lost direct sizes are the two false EU 1 ml sizes, US L'Aventure 100 ml, US Club de Nuit Intense Man 10 ml, and US Hersh 2 100 ml. L'Aventure can still be estimated from its other bottles. US Ultra Mâle 75 ml reappears because the existing inverted-price rule now sees only two unambiguous shops for 125 ml, tying the two shops at 75 ml. Its product identity is unverified in the saved records.

Measured, on the live service's stored readings (184 readings of 102 perfumes, exported read-only on 2 December 2026, with shop addresses). Hersh 2's two jomashop prices are two products: 56.99 is the page `hersh-lahab-unisex-harsh-lahab-edp-…` and 80.74 is `alezz-oud-unisex-hersh-2-edp-…`. Before this change the lowest price, another perfume's, was the answer. So within one shop's conflicting offers for a size, an offer whose page address names every word and number of the perfume's name is kept and the others are dropped (`ownOffers`). When the addresses cannot tell, the group stays out. Of the 32 live conflicting groups this resolves Hersh 2 only: Hersh 2 now answers 80.74, its own page's price.

Measured, on the same export. Dropping a conflicting group also moved the usual bottle of two US perfumes (Dior Sauvage from 100 to 60 ml, Dior Homme Intense from 100 to 50 ml), because the shop no longer counted toward 100 ml. `usualSize` now counts every shop that lists a size. Replayed through `answer()` on all 184 readings: 21 answers change, no usual bottle changes size, none loses its price. The changes: the two 2 ml Parfums de Marly estimates, Hersh 2, and prices that move by one shop's conflicting quotes (Aventus US 429.79 to 455.00, Tobacco Vanille Parfum US 370.00 to 460.00, where one of the dropped offers was a dupe "inspired by" it at 58 USD).

Measured. Selected shop-size groups change from 482 to 470 in the EU and from 398 to 378 in the US. Final retained sizes change from 224 to 220. The combined fixes give EUR 18.37 for Delina and EUR 11.73 for Layton at 2 ml. The changes from the size-only fix reflect different shop counts and quotes.

## List ownership

Measured. The old ownership function accepts a page without checking it when fewer than three shop addresses are readable. The new path extracts the main image and ratings with the same extractor used for detail pages, then calls the same `ownPage` rule. The old shop-address ownership rule and its three obsolete tests are removed. A second foreign photo records a failed reading and preserves previous offers. A valid photo on retry permits storage.

Measured. All 46 real saved photos match. The synthetic service regression covers foreign photos with zero and two readable shop addresses, recovery on the second reading, and a photo that matches the house only with and without ratings. Existing tests retain acceptance when there is no photo.

Not verified. No fake list page is saved. It remains unknown whether a fake list page carries the other perfume's photo, as fake detail pages do. The synthetic test proves the decision for that input, not that the source produces it. Existing cached pages cannot be retroactively checked without their HTML.

## Regression and documentation evidence

Measured. Each fault has a signed failing-test commit followed by a signed fix commit.

| Unit | Before fix | After fix |
| --- | --- | --- |
| Wrong size | `Tests: 1 failed, 516 passed, 517 total` | `Tests: 517 passed, 517 total` |
| Conflicting shop prices | `Tests: 2 failed, 72 passed, 74 total` in the focused price suite | `Tests: 518 passed, 518 total` |
| Sparse-link ownership | `Tests: 1 failed, 78 passed, 79 total` in the focused service suite | `Tests: 516 passed, 516 total` across 29 suites, after removing three obsolete ownership tests |

Measured. The offline leave-one-out check changes from 186 estimates with 10.147 percent median relative error and 24.041 percent at the 80th percentile to 183 with 10.042 percent and 23.445 percent. The populations differ, so this is not an independent accuracy improvement. Public docs round the current containment bounds up to 11 and 24 percent. The cross-market check has 64 shared bottle sizes across 28 perfumes. At the explicit fixed comparison rate of 1 EUR = 1.09 USD, the ratios range from 0.5354 to 2.1847. The earlier unrepeatable shelf coverage count is removed from the guide.

Measured. The TypeScript build and changed-source lint pass. Whole-repository lint fails on existing errors, including test `require` imports, unknown lint rules, and a generated declaration. The built baseline and final tree both report 55 problems, with 31 errors and 24 warnings. No unrelated lint changes are included.

## Remaining concerns outside these three faults

Measured. The saved cards mix 33 and 35 ml for Grand Soir and Baccarat Rouge 540. Grand Soir also has an 11 ml quote at EUR 135 beside 33 and 35 ml at that price. Inferred. A travel-set total may have been attached to an individual vial size. No shop product page was requested, so these sizes remain unresolved.

Measured. EU Terre d'Hermès 30 ml costs EUR 104.99 beside 75 ml at a EUR 95 median and 125 ml at EUR 98.44. The source list has an unusual size-price relationship. Product identity remains unverified for affiliate-only cards.

Measured. Cedrat Boise's breuninger 120 ml card remains at EUR 174 while directly readable ordinary-product cards are EUR 139 and one Intense card is EUR 174. Inferred. The affiliate-only singleton may still be an Intense quote. Duplicate exclusion cannot detect a lone wrong product.

Measured. Stored US records lack shop addresses and retain mixed prices, including Dior Homme Intense's EUR-independent USD 135 and 165 shop quotes. Duplicate exclusion addresses ambiguity, but cannot prove the identity of singleton quotes or genuine discounts. No live source request or production deployment was performed.
