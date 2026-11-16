# Pennyglide Figma implementation map

Design: https://www.figma.com/design/MzDq8rYFLNJx4vaTOIYTJB

| Figma screen | React implementation |
|---|---|
| Desktop overview 5:2 | Dashboard; overview-kpis, overview-mid, overview-bottom |
| Desktop transactions 68:260 | Transactions page, category review and correction |
| Desktop simulator 68:358 | Purchase simulator page, three scenarios |
| Desktop goals 68:450 | Savings goals, virtual allocation, reconciliation |
| Desktop reports 68:542 | Reports page, category breakdown and cash flow |
| iPhone home 7:2 | mobile-finance-pulse and mobile-monthly; mobile goal/review |
| iPhone tabs 7:65, 7:136, 7:195 | mobile bottom navigation and page state |

All major graphic materials and the approved logo are actual local exports of Figma vectors, stored in frontend/public/figma.

Theme switch: View Transitions API and animated wavy clip-path (~780ms) where supported; immediate fallback on unsupported browsers or reduced-motion preference.

Entrances: existing CSS staggered card/reveal animation, triggered per React page. Not an infinitely looping animation.

Verified at source level only: exact SVG assets downloaded, TSX markup enhanced, API calls kept backward compatible. npm build, cargo build and actual 1920x1080/430x932 browser screenshots have NOT been run here.
