//! The shop an offer found on the web is from, and which of such offers count: the house's
//! own shop, a host's country storefronts, the offers in the market's currency, and one
//! offer per shop, size and price (webOffers.ts).

use std::collections::HashSet;

use url::Url;

use crate::catalog::markets::{Market, market_currency};
use crate::catalog::prices::{Offer, Rates, convert, number_key};
use crate::catalog::web_discovery::{hostname, registrable};
use crate::js;

/// Whether the shop at an address is the house's own: its domain's name is the house's,
/// written together ("dior.com", "dior.fr" for Dior), or ends it and is six letters or
/// more ("franciskurkdjian.com" for Maison Francis Kurkdjian, not "kurk.com").
///
/// An address that is none is no house's shop (the TypeScript's `new URL` threw).
pub fn house_shop(url: &str, house: &str) -> bool {
    let host = hostname(url);
    let Some(name) = registrable(&host).map(|domain| domain.without_suffix).filter(|name| !name.is_empty()) else { return false };
    // Without its accents, in lower case, letters and digits only. What is left of a letter
    // taken apart is ASCII or dropped, so nothing else needs its case changed.
    let compact: String = js::nfkd(house).chars().map(|c| c.to_ascii_lowercase()).filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit()).collect();
    compact == name || (name.len() >= 6 && name.bytes().all(|c| c.is_ascii_lowercase()) && compact.ends_with(name))
}

/// The two-letter codes that are regions, as ICU names them in English (the TypeScript
/// asked `Intl.DisplayNames`; tools/golden/web_offers.cjs lists them from its Node 22,
/// ICU 78): the countries, and what stands for one ("eu", "uk", "un").
const REGIONS: &str = "ac ad ae af ag ai al am an ao aq ar as at au aw ax az ba bb bd be bf bg bh bi bj bl bm bn bo bq \
    br bs bt bu bv bw by bz ca cc cd cf cg ch ci ck cl cm cn co cp cq cr cs cu cv cw cx cy cz dd de \
    dg dj dk dm do dy dz ea ec ee eg eh er es et eu ez fi fj fk fm fo fr fx ga gb gd ge gf gg gh gi \
    gl gm gn gp gq gr gs gt gu gw gy hk hm hn hr ht hu hv ic id ie il im in io iq ir is it je jm jo \
    jp ke kg kh ki km kn kp kr kw ky kz la lb lc li lk lr ls lt lu lv ly ma mc md me mf mg mh mk ml \
    mm mn mo mp mq mr ms mt mu mv mw mx my mz na nc ne nf ng nh ni nl no np nr nu nz om pa pe pf pg \
    ph pk pl pm pn pr ps pt pw py qa qo re rh ro rs ru rw sa sb sc sd se sg sh si sj sk sl sm sn so \
    sr ss st su sv sx sy sz ta tc td tf tg th tj tk tl tm tn to tp tr tt tv tw tz ua ug uk um un us \
    uy uz va vc vd ve vg vi vn vu wf ws xa xb xk yd ye yt yu za zm zr zw zz";
/// The two-letter codes that are languages, likewise.
const LANGUAGES: &str = "aa ab ae af ak am an ar as av ay az ba be bg bh bi bm bn bo br bs ca ce ch co cr cs cu cv cy da \
    de dv dz ee el en eo es et eu fa ff fi fj fo fr fy ga gd gl gn gu gv ha he hi ho hr ht hu hy hz \
    ia id ie ig ii ik in io is it iu iw ja ji jv jw ka kg ki kj kk kl km kn ko kr ks ku kv kw ky la \
    lb lg li ln lo lt lu lv mg mh mi mk ml mn mo mr ms mt my na nb nd ne ng nl nn no nr nv ny oc oj \
    om or os pa pi pl ps pt qu rm rn ro ru rw sa sc sd se sg sh si sk sl sm sn so sq sr ss st su sv \
    sw ta te tg th ti tk tl tn to tr ts tt tw ty ug uk ur uz ve vi vo wa wo xh yi yo za zh zu";
/// The three-letter codes that are languages, likewise.
const LANGUAGES_OF_THREE: &str = "aar abk ace ach ada adp ady aeb afh afr agq ain ajt aju aka akk akz alb ale aln als alt amh ang \
    ann anp ara arb arc arg arm arn aro arp arq ars arw ary arz asa ase asm ast atj ava ave avk awa \
    aym ayr aze azj bak bal bam ban baq bar bas bax bbc bbj bcc bcl bej bel bem ben bew bez bfd bfq \
    bgc bgn bho bih bik bin bis bjn bkm bla blg blo blt bod bos bpy bqi bra bre brh brx bss bua bug \
    bul bum bur bxk bxr byn byv cad car cat cay cch ccp ceb ces cgg cha chb che chg chi chk chm chn \
    cho chp chr chu chv chy cic ckb clc cld cls cmn cnr cop cor cos cps cre crg crh crj crk crl crm \
    crr crs csb csw cwd cym cze dak dan dar dav del den deu dgo dgr dhd dik din diq div dje doi drh \
    drw dsb dtp dua dum dut dyo dyu dzg dzo ebu efi egl egy eka ekk ell elx emk eng enm epo esk est \
    esu eus ewe ewo ext fan fao fas fat fij fil fin fit fon fra frc fre frm fro frp frr frs fry fuc \
    ful fur gaa gag gan gay gaz gba gbo gbz geo ger gez gil gla gle glg glk glv gmh gno goh gom gon \
    gor got grb grc gre grn gsw guc gug guj gur guz gwi gya hai hak hat hau haw hax hbs hdn hea heb \
    her hif hil hin hit hmn hmo hnj hrv hsb hsn hun hup hur hye iba ibb ibo ice ido iii ike ikt iku \
    ile ilo ina ind inh ipk isl ita izh jam jav jaw jbo jgo jmc jpn jpr jrb jut kaa kab kac kaj kal \
    kam kan kas kat kau kaw kaz kbd kbl kcg kde kea kek ken kfo kgp kha khk khm kho khq khw kik kin \
    kir kiu kkj kln kmb kmr knc kng koi kok kom kon kor kos kpe kpv krc kri krj krl kru ksb ksf ksh \
    ktr kua kum kur kut kwk kxl kxv kzj kzt lad lag lah lam lao lat lav lez lfn lij lil lim lin lit \
    liv lkt lmo lol lou loz lrc lsm ltg ltz lua lub lug lui lun luo lus luy lvs lzh lzz mac mad maf \
    mag mah mai mak mal man mao mar mas may mde mdf mdr men mer mfe mga mgh mgo mhr mic min mkd mlg \
    mlt mnc mni moe moh mol mon mos mri mrj msa mua mul mup mus mwl mwr mwv mya mye myv mzn nan nap \
    naq nau nav nbl nde ndo nds nep new nia niu njo nld nmg nnh nno nob nog non nor nov npi nqo nso \
    nus nwc nya nym nyn nyo nzi oci ojb ojc ojg oji ojs ojw oka ori orm ory osa oss ota pag pal pam \
    pan pap pau pbu pcd pcm pdc pdt peo per pes pfl phn pis pli plt pmk pms pnb pnt pol pon por pqm \
    prg pro prp prs pus quc que qug quz raj rap rar rgn rhg rif rmy rof roh rom ron rtm rue rug rum \
    run rup rus rwk sad sag sah sam san saq sas sat saz sba sbp scc scn sco scr sdc sdh see seh sei \
    sel ses sga sgs shi shn shu sid sin slh sli slk slo slv sly sma smd sme smj smn smo sms sna snb \
    snd snk sog som sot spa spy sqi src srd srn srp srr ssw ssy stq str suk sun sus sux swa swb swc \
    swe swh syc syr szl tah tam tat tce tcy tdu tel tem teo ter tet tgk tgl tgx tha tht tib tig tir \
    tiv tkl tkr tlh tli tly tmh tnf tog tok ton tpi tru trv trw tsd tsi tsn tso ttm ttq ttt tuk tum \
    tur tvl twi twq tyv tzm udm uga uig ukr umb umu urd uzb uzn vai vec ven vep vie vls vmf vmw vol \
    vot vro vun wae wal war was wbp wel wln wol wuu xal xho xmf xnr xog xpe xsl yao yap yav ybb ydd \
    yid yor yrl yue zai zap zbl zea zen zgh zha zho zsm zul zun zxx zyb zza";

/// Whether a table of codes of one length, in order and a space apart, lists a code
fn listed(table: &str, code: &str) -> bool {
    let (table, code) = (table.as_bytes(), code.as_bytes());
    let width = code.len() + 1;
    let (mut low, mut high) = (0, table.len().div_ceil(width));
    while low < high {
        let middle = usize::midpoint(low, high);
        match table.get(middle * width..middle * width + code.len()).map(|entry| entry.cmp(code)) {
            Some(std::cmp::Ordering::Less) => low = middle + 1,
            Some(std::cmp::Ordering::Greater) => high = middle,
            Some(std::cmp::Ordering::Equal) => return true,
            None => return false,
        }
    }
    false
}

fn lower_letters(code: &str) -> bool {
    code.bytes().all(|c| c.is_ascii_lowercase())
}

fn region(code: &str) -> bool {
    code.len() == 2 && lower_letters(code) && listed(REGIONS, code)
}

fn language(code: &str) -> bool {
    lower_letters(code) && (code.len() == 2 && listed(LANGUAGES, code) || code.len() == 3 && listed(LANGUAGES_OF_THREE, code))
}

/// The shop an offer is from: its host, and the country storefront when the address starts
/// with one ("lush.com/de" for lush.com/de/de/p/…, "dior.com/fr_fr", "louisvuitton.com/fra-fr").
/// One host's country storefronts ask their own prices; each is a shop of its own.
///
/// "" for an address that is none (the TypeScript's `new URL` threw).
pub fn storefront(url: &str) -> String {
    let Ok(at) = Url::parse(url) else { return String::new() };
    let host = at.host_str().unwrap_or("");
    let host = host.strip_prefix("www.").unwrap_or(host);
    let first_raw = at.path().split('/').nth(1).unwrap_or("");
    // A storefront prefix is at most 3-letter language + separator + 2-letter region (6 ASCII bytes)
    if (2..=6).contains(&first_raw.len()) && first_raw.is_ascii() {
        let first = first_raw.to_ascii_lowercase();
        let mut parts = first.split(['-', '_']);
        let (lead, country, more) = (parts.next().unwrap_or(""), parts.next(), parts.next().is_some());
        let local = !more
            && match country {
                None => lead.len() == 2 && (region(lead) || language(lead)),
                Some(country) => language(lead) && region(country),
            };
        if local {
            return format!("{host}/{first}");
        }
    }
    host.to_owned()
}

/// The offers that count in a market: those in its currency, or, when there are none, those
/// whose currency can be brought to it by the table of rates. `currency` reads an offer's.
pub fn market_offers<T>(offers: Vec<T>, currency: impl Fn(&T) -> &str, market: Market, table: Option<&Rates>) -> Vec<T> {
    let own = market_currency(market);
    if offers.iter().any(|offer| currency(offer) == own) {
        return offers.into_iter().filter(|offer| currency(offer) == own).collect();
    }
    offers.into_iter().filter(|offer| convert(1.0, currency(offer), own, table).is_some()).collect()
}

/// One offer per host, size and price: a shop's storefronts asking the same are one offer
/// (the first, in the order given), and storefronts asking different prices are each kept.
///
/// An offer whose link is no address counts by a host that is none (the TypeScript's
/// `new URL` threw; no offer made here has such a link).
pub fn distinct_offers(offers: Vec<Offer>) -> Vec<Offer> {
    let mut seen: HashSet<(String, u64, u64, String)> = HashSet::with_capacity(offers.len());
    offers
        .into_iter()
        .filter(|offer| {
            let host = offer.link.as_deref().filter(|link| !link.is_empty()).map(hostname);
            let shop = match host.as_deref() {
                Some(h) => h.strip_prefix("www.").unwrap_or(h).to_owned(),
                None => offer.shop.clone(),
            };
            seen.insert((shop, number_key(offer.ml), number_key(offer.price), offer.currency.clone()))
        })
        .collect()
}

#[cfg(test)]
#[path = "web_offers_test.rs"]
mod tests;
