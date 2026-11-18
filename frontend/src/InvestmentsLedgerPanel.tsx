import {useCallback,useEffect,useState} from 'react';
import {Check,RefreshCw} from 'lucide-react';
import {api} from './api';
import type {PooledInvestment,InvestmentMarketDataStatus} from './types';

const rupiah=(n:number)=>'Rp '+new Intl.NumberFormat('id-ID',{maximumFractionDigits:0}).format(n);
const fractional=(n:number)=>'Rp '+new Intl.NumberFormat('id-ID',{maximumFractionDigits:2}).format(n);
const percent=(n:number)=>new Intl.NumberFormat('id-ID',{minimumFractionDigits:2,maximumFractionDigits:4}).format(n)+'%';
const today=()=>{const d=new Date(),p=(n:number)=>String(n).padStart(2,'0');return d.getFullYear()+'-'+p(d.getMonth()+1)+'-'+p(d.getDate());};
const uid=()=>crypto.randomUUID();
const integer=(v:string,min:number,max=1_000_000_000_000)=>{
  if(v.trim()===''||!/^\d+$/.test(v.trim()))return null;
  const n=Number(v);return Number.isSafeInteger(n)&&n>=min&&n<=max?n:null;
};
const display=(v:number|null|undefined)=>v==null?'Belum tersedia':rupiah(v);

export default function InvestmentsLedgerPanel({onLedgerChange}:{onLedgerChange?:()=>void}){
  const [pool,setPool]=useState<PooledInvestment|null>(null);
  const [market,setMarket]=useState<InvestmentMarketDataStatus|null>(null);
  const [busy,setBusy]=useState(false),[loading,setLoading]=useState(true);
  const [message,setMessage]=useState(''),[error,setError]=useState('');
  const [ticker,setTicker]=useState('BMRI'),[lots,setLots]=useState(''),[average,setAverage]=useState('');
  const [positionDate,setPositionDate]=useState(today),[confirm,setConfirm]=useState(false);
  const [positionKey,setPositionKey]=useState(uid);
  const [rdn,setRdn]=useState(''),[rdnDate,setRdnDate]=useState(today);
  const [divTicker,setDivTicker]=useState('BMRI'),[divValue,setDivValue]=useState('');
  const [divDate,setDivDate]=useState(today),[divKey,setDivKey]=useState(uid);
  const [buyTicker,setBuyTicker]=useState('BMRI'),[buyLots,setBuyLots]=useState('');
  const [buyPrice,setBuyPrice]=useState(''),[buyFee,setBuyFee]=useState('0');
  const [buyDate,setBuyDate]=useState(today),[buyKey,setBuyKey]=useState(uid);
  const [historicalConfirmed,setHistoricalConfirmed]=useState(false);
  const [quoteTicker,setQuoteTicker]=useState('BMRI'),[quotePrice,setQuotePrice]=useState('');
  const [quoteDate,setQuoteDate]=useState(today),[refreshBusy,setRefreshBusy]=useState(false);
  const refresh=useCallback(async()=>{
    const [data,quotes]=await Promise.all([api.investmentPool(),api.investmentMarketDataStatus()]);
    setPool(data);setMarket(quotes);
  },[]);
  useEffect(()=>{
    let alive=true;
    void refresh().catch(e=>{if(alive)setError((e as Error).message)})
      .finally(()=>{if(alive)setLoading(false)});
    return()=>{alive=false};
  },[refresh]);
  async function save(fn:()=>Promise<unknown>,success:string,onSuccess?:()=>void){
    if(busy)return;
    setBusy(true);setError('');setMessage('');
    try{await fn();await refresh();onLedgerChange?.();onSuccess?.();setMessage(success);}
    catch(e){setError((e as Error).message)}
    finally{setBusy(false)}
  }
  async function refreshEod(){
    if(refreshBusy||!market?.key_configured||!market.licensed_vendor_entitlement_confirmed)return;
    setRefreshBusy(true);setError('');setMessage('');
    try{
      const x=await api.refreshInvestmentEod();await refresh();
      setMessage('EOD: '+x.updated+' diperbarui, '+x.failed+' gagal, '+x.skipped+' dilewati. '+x.message);
    }catch(e){setError((e as Error).message)}
    finally{setRefreshBusy(false)}
  }
  const count=integer(lots,1,100_000),contributions=pool?.contribution_total??0;
  const avgValid=/^\d+(?:\.\d{1,2})?$/.test(average)&&Number(average)>0;
  const initialBasis=count!==null&&avgValid?Math.round(count*100*Number(average)):0;
  const canOpen=count!==null&&avgValid&&initialBasis>0&&
    Number.isSafeInteger(initialBasis)&&initialBasis<=1_000_000_000_000&&
    /^[A-Z0-9]{2,8}$/.test(ticker)&&confirm&&positionDate<=today();
  const cashValue=integer(rdn,0),cashSet=pool?.cash.initial!=null;
  const divAmount=integer(divValue,1);
  const lotCount=integer(buyLots,1,100_000),unitPrice=integer(buyPrice,1,100_000_000),fee=integer(buyFee,0);
  const cost=lotCount!=null&&unitPrice!=null&&fee!=null?lotCount*100*unitPrice+fee:null;
  const holdings=pool?.positions??[];
  const hasTicker=(symbol:string)=>holdings.some(h=>h.ticker===symbol);
  const holdingForBuy=holdings.find(h=>h.ticker===buyTicker);
  const openingAsOf=holdingForBuy?.opening_as_of??null;
  const isHistorical=!!openingAsOf&&buyDate<=openingAsOf;
  const cashAsOf=pool?.cash.as_of??null;
  const historicalDividendTotal=(pool?.dividends??[]).reduce((sum,item)=>sum+item.amount,0);
  const paidByTrade=(pool?.dividends??[]).filter(item=>item.date<=buyDate)
    .reduce((sum,item)=>sum+item.amount,0);
  const spentByTrade=(pool?.reinvestments??[]).filter(item=>item.date<=buyDate)
    .reduce((sum,item)=>sum+item.cost,0);
  const eligibleByTrade=Math.max(0,paidByTrade-spentByTrade);
  const dateAfterBaseline=!!cashAsOf&&buyDate>cashAsOf;
  const accountedRdnAtTrade=dateAfterBaseline?
    (pool?.cash.initial??0)+
    (pool?.dividends??[]).filter(item=>item.date>cashAsOf!&&item.date<=buyDate)
      .reduce((sum,item)=>sum+item.amount,0)-
    (pool?.reinvestments??[]).filter(item=>item.date>cashAsOf!&&item.date<=buyDate)
      .reduce((sum,item)=>sum+item.cost,0)
    :eligibleByTrade;
  const latestReinvestDate=(pool?.reinvestments??[])
    .reduce((latest,item)=>item.date>latest?item.date:latest,'');
  const reinvestReady=cost!=null&&cost>0&&Number.isSafeInteger(cost)&&
    buyDate>=latestReinvestDate&&(!isHistorical||historicalConfirmed)&&
    cost<=eligibleByTrade&&
    cost<=(pool?.dividend_cash_available??0)&&cost<=accountedRdnAtTrade&&
    (!dateAfterBaseline||cost<=(pool?.cash.balance??-1));
  const dividendPostingNote=!cashAsOf
    ? 'Dividen neto otomatis masuk kas/RDN yang tercatat pada tanggal pembayaran. Saldo ini belum diverifikasi terhadap laporan broker.'
    : divDate<=cashAsOf
      ? 'Dividen ini bertanggal sebelum/tepat pada snapshot RDN ('+cashAsOf+'). Hak investor dicatat, tetapi saldo kas RDN tidak ditambah lagi agar tidak terhitung dua kali.'
      : 'Dividen setelah snapshot RDN akan menambah saldo kas sekuritas dan dibagi sesuai persentase kepemilikan.';
  const reinvestProblem=cost===null||!Number.isSafeInteger(cost)||cost<=0
    ? 'Masukkan jumlah lot, harga per lembar, dan fee yang valid.'
    : isHistorical&&!historicalConfirmed
      ? 'Konfirmasi bahwa pembelian ini SUDAH TERMASUK dalam '+holdingForBuy?.lots+
        ' lot dan average buy gabungan pada posisi awal '+openingAsOf+
        '. Lot dan cost basis tidak akan ditambahkan lagi.'
      : buyDate<latestReinvestDate
      ? 'Tanggal tidak boleh lebih awal dari reinvestasi terakhir ('+latestReinvestDate+').'
      : cost>eligibleByTrade
        ? 'Dividen yang sudah diterima sampai '+buyDate+' belum cukup. Kekurangan: '+rupiah(cost-eligibleByTrade)+'.'
        : cost>(pool?.dividend_cash_available??0)
          ? 'Dividen tersisa setelah seluruh reinvestasi masih kurang: '+rupiah(cost-(pool?.dividend_cash_available??0))+'.'
          : cost>accountedRdnAtTrade
            ? 'Kas RDN yang tercatat pada tanggal transaksi belum cukup. Kekurangan: '+rupiah(cost-accountedRdnAtTrade)+'.'
            : dateAfterBaseline&&cost>(pool?.cash.balance??-1)
              ? 'Saldo RDN terverifikasi saat ini belum cukup. Kekurangan: '+rupiah(cost-(pool?.cash.balance??0))+'.'
              : null;
  const cashSource=pool?.cash.status==='reconciled_baseline'
    ? 'Berdasarkan saldo broker yang direkonsiliasi'
    : pool?.cash.status==='dividend_ledger_only'
      ? 'Kas dari dividen dan reinvestasi tercatat · belum diverifikasi ke broker'
      : 'Belum ada kas masuk yang tercatat atau saldo broker yang diverifikasi';
  useEffect(()=>{
    if(pool?.positions.length){
      const symbols=pool.positions.map(h=>h.ticker);
      setDivTicker(previous=>symbols.includes(previous)?previous:symbols[0]);
      setBuyTicker(previous=>symbols.includes(previous)?previous:symbols[0]);
      setQuoteTicker(previous=>symbols.includes(previous)?previous:symbols[0]);
    }
  },[pool]);

  return <section className="pooled" aria-label="Investasi bersama">
    <div className="pooled-header">
      <div><div className="kicker">INVESTMENTS · PORTOFOLIO GABUNGAN</div><h2>Investasi bersama</h2>
        <p>Modal kontribusi menentukan persentase. Total lot dan average buy adalah milik portofolio gabungan, bukan per investor.</p>
      </div>
      <button type="button" className="secondary" disabled={busy||loading}
        onClick={()=>void save(()=>refresh(),'Data diperbarui.')}><RefreshCw size={15}/> Refresh</button>
    </div>
    {loading&&<p role="status">Memuat posisi investasi…</p>}
    {error&&<p className="gmail-error" role="alert">{error}</p>}
    {message&&<p className="investment-saved" role="status">{message}</p>}
    {pool&&<>
      <div className="pooled-stats">
        <article className="card"><small>Kontribusi modal historis</small><strong>{rupiah(contributions)}</strong><p>Dasar persentase, bukan cash</p></article>
        <article className="card"><small>Cost basis seluruh saham</small><strong>{rupiah(pool.total_cost_basis)}</strong></article>
        <article className="card"><small>Unrealized profit/loss</small><strong>{display(pool.unrealized_pnl)}</strong><p>Close terakhir − average buy</p></article>
        <article className="card"><small>Cash / RDN tercatat</small><strong>{display(pool.cash.balance)}</strong><p>{cashSource}</p></article>
      </div>
      <section className="card investment-ledger-card pooled-data-card">
        <h3>Kepemilikan berdasarkan kontribusi</h3>
        <p>Hak ekonomi dan hasil investasi dibagi otomatis sesuai persentase, bukan lot pembelian historis.</p>
        <div className="investment-table-wrap"><table className="investment-table pooled-responsive-table">
          <thead><tr><th scope="col">Investor</th><th scope="col">Modal kontribusi</th><th scope="col">Kepemilikan</th>
            <th scope="col">Bagian unrealized P/L</th><th scope="col">Dividen (akumulasi)</th><th scope="col">Estimasi hak portofolio</th></tr></thead>
          <tbody>{pool.investors.map(person=><tr key={person.id}>
            <td data-label="Investor"><strong>{person.name}</strong></td>
            <td data-label="Modal kontribusi">{rupiah(person.contribution)}</td>
            <td data-label="Kepemilikan"><strong>{contributions>0?percent(person.ownership_percent):'—'}</strong></td>
            <td data-label="Bagian unrealized P/L">{display(person.unrealized_pnl)}</td>
            <td data-label="Dividen akumulasi">{rupiah(person.dividends_received)}</td>
            <td data-label="Estimasi hak portofolio">{display(person.estimated_equity)}</td>
          </tr>)}</tbody></table></div>
        {contributions===0&&<p className="investment-price-warning">Kontribusi modal belum tercatat; persentase tidak dapat dihitung.</p>}
        <small>Persentase internal berdasarkan modal; tidak menyatakan kepemilikan saham secara hukum di rekening sekuritas.</small>
      </section>
      <section className="card investment-ledger-card pooled-data-card">
        <h3>Aset gabungan</h3>
        <div className="investment-table-wrap"><table className="investment-table pooled-responsive-table">
          <thead><tr><th scope="col">Ticker</th><th scope="col">Total lot</th><th scope="col">Average buy</th><th scope="col">Cost basis</th>
            <th scope="col">Close terakhir</th><th scope="col">Nilai pasar</th><th scope="col">Unrealized P/L</th><th scope="col">Tanggal / sumber</th></tr></thead>
          <tbody>{holdings.map(item=><tr key={item.ticker}>
            <td data-label="Ticker"><strong>{item.ticker}</strong></td>
            <td data-label="Total lot">{item.lots}</td>
            <td data-label="Average buy">{fractional(item.average_buy)}</td>
            <td data-label="Cost basis">{rupiah(item.cost_basis)}</td>
            <td data-label="Close terakhir">{display(item.close)}</td>
            <td data-label="Nilai pasar">{display(item.market_value)}</td>
            <td data-label="Unrealized P/L">{display(item.unrealized_pnl)}</td>
            <td data-label="Tanggal / sumber">{item.close_as_of??'Belum ada'} · {item.price_source??'Tidak tersedia'}</td>
          </tr>)}</tbody></table></div>
        {!holdings.length&&<p>Belum ada posisi gabungan. Rekam total lot dan average buy di bawah tanpa histori pembelian.</p>}
      </section>
      <section className="card investment-ledger-card">
        <h3>Harga penutupan terakhir (EOD)</h3>
        <p>API key saja belum cukup. Backend harus mengenali key, izin penyedia, dan ticker yang sudah tercatat.</p>
        <div className="pooled-status">
          <span>Key: <strong>{market?.key_configured?'terdeteksi':'tidak terdeteksi'}</strong></span>
          <span>Entitlement: <strong>{market?.licensed_vendor_entitlement_confirmed?'terkonfirmasi':'belum terkonfirmasi'}</strong></span>
          <span>Mode: <strong>{market?.refresh_mode??'—'}</strong></span>
          <span>Ticker: <strong>{market?.total_held_symbols??0}</strong></span>
        </div>
        {market?.symbols.map(item=><p key={item.ticker} className="investment-form-note">
          <strong>{item.ticker}</strong> · {item.quote_as_of??'belum ada close'} · {item.source??'tanpa sumber'}
          {item.last_provider_error_code&&' · Error: '+item.last_provider_error_code}
          {item.stale&&' · Data lama'}
        </p>)}
        <button className="secondary" type="button" disabled={refreshBusy||busy||!market?.key_configured||
          !market.licensed_vendor_entitlement_confirmed||(market.total_held_symbols??0)===0}
          onClick={()=>void refreshEod()}><RefreshCw size={15}/> {refreshBusy?'Mengambil EOD…':'Refresh EOD'}</button>
        <form className="pooled-fields" onSubmit={e=>{
          e.preventDefault();const n=integer(quotePrice,1,100_000_000);if(n===null)return;
          void save(()=>api.investmentQuote({ticker:quoteTicker,
            price:n,as_of:quoteDate}),
            'Harga manual disimpan.',()=>setQuotePrice(''));
        }}>
          <label>Ticker<input required maxLength={8} value={quoteTicker}
            onChange={e=>setQuoteTicker(e.target.value.toUpperCase())}/></label>
          <label>Close manual / lembar (Rp)<input required type="number" min="1"
            value={quotePrice} onChange={e=>setQuotePrice(e.target.value)}/></label>
          <label>Tanggal close<input required type="date" max={today()} value={quoteDate}
            onChange={e=>setQuoteDate(e.target.value)}/></label>
          <button type="submit" className="secondary" disabled={busy||integer(quotePrice,1,100_000_000)===null}>Simpan close</button>
        </form>
      </section>
      <div className="pooled-forms">
        <form className="card investment-ledger-card" onSubmit={e=>{
          e.preventDefault();if(!canOpen)return;
          void save(()=>api.investmentOpeningPosition({request_id:positionKey,
            ticker,date:positionDate,lots:count!,average_buy:average,
            note:'Posisi lama portofolio gabungan',allocations:[]}),
            'Posisi gabungan dicatat tanpa pembelian fiktif.',()=>{
              setPositionKey(uid());setLots('');setAverage('');setConfirm(false);
            });
        }}>
          <div className="kicker">01 · SAHAM AWAL</div><h3>Posisi yang sudah dimiliki</h3>
          <p>Cukup total lot dan average buy gabungan. Tidak perlu pembagian lot investor atau histori BUY.</p>
          <div className="pooled-fields">
            <label>Ticker<input required maxLength={8} value={ticker} onChange={e=>setTicker(e.target.value.toUpperCase())}/></label>
            <label>Total lot<input required type="number" step="1" min="1" value={lots} onChange={e=>setLots(e.target.value)}/></label>
            <label>Average buy (Rp/lembar)<input required type="text" inputMode="decimal" placeholder="4321.25"
              value={average} onChange={e=>setAverage(e.target.value)}/></label>
            <label>Tanggal posisi<input required type="date" max={today()} value={positionDate} onChange={e=>setPositionDate(e.target.value)}/></label>
          </div>
          <p>Cost basis: <strong>{initialBasis?rupiah(initialBasis):'—'}</strong></p>
          <label className="pooled-confirm"><input type="checkbox" checked={confirm} onChange={e=>setConfirm(e.target.checked)}/>
            Saya sudah memverifikasi total lot dan average buy gabungan.</label>
          <button type="submit" className="primary" disabled={busy||!canOpen}><Check size={15}/> Simpan posisi</button>
        </form>
        <form className="card investment-ledger-card" onSubmit={e=>{
          e.preventDefault();if(cashValue===null)return;
          void save(()=>api.investmentPoolCash(cashValue,rdnDate),'Saldo RDN aktual disimpan.',()=>setRdn(''));
        }}>
          <div className="kicker">02 · CASH RDN</div><h3>Sisa kas di sekuritas</h3>
          <p>Dividen otomatis masuk kas/RDN yang tercatat. Gunakan form ini hanya untuk mencocokkan saldo aktual dari laporan broker pada tanggal tertentu. Kontribusi investor tidak dihitung sebagai cash.</p>
          <div className="pooled-fields">
            <label>Kas aktual (Rp)<input required type="number" step="1" min="0" value={rdn} onChange={e=>setRdn(e.target.value)}/></label>
            <label>Tanggal saldo<input required type="date" max={today()} value={rdnDate} onChange={e=>setRdnDate(e.target.value)}/></label>
          </div>
          <p>Saldo tercatat: <strong>{display(pool.cash.balance)}</strong> · {cashSource}</p>
          <button type="submit" className="primary" disabled={busy||cashValue===null||
            (cashSet&&(pool.dividends.length>0||pool.reinvestments.length>0))}>
            {cashSet?'Perbaiki baseline':'Simpan cash RDN'}</button>
          {cashSet&&(pool.dividends.length>0||pool.reinvestments.length>0)&&
            <p className="investment-form-note">Saldo awal terkunci setelah ada transaksi baru untuk melindungi histori.</p>}
        </form>
        <form className="card investment-ledger-card" onSubmit={e=>{
          e.preventDefault();if(divAmount===null)return;
          void save(()=>api.investmentPoolDividend({
            request_id:divKey,ticker:divTicker,date:divDate,amount:divAmount,note:'',
          }),'Dividen neto dibagi sesuai persentase.',()=>{setDivKey(uid());setDivValue('');});
        }}>
          <div className="kicker">03 · DIVIDEN</div><h3>Dividen diterima</h3>
          <p>Dividen neto otomatis menambah cash/RDN pada tanggal diterima, dan haknya dibagikan sesuai persentase modal investor.</p>
          <div className="pooled-fields">
            <label>Ticker<select value={divTicker} onChange={e=>setDivTicker(e.target.value)}>
              {!holdings.length&&<option value="BMRI">BMRI</option>}
              {holdings.map(h=><option key={h.ticker} value={h.ticker}>{h.ticker}</option>)}
            </select></label>
            <label>Dividen neto (Rp)<input required type="number" step="1" min="1"
              value={divValue} onChange={e=>setDivValue(e.target.value)}/></label>
            <label>Tanggal pembayaran<input required type="date" max={today()} value={divDate}
              onChange={e=>setDivDate(e.target.value)}/></label>
          </div>
          <p className="investment-form-note" role="status">{dividendPostingNote}</p>
          {contributions<=0&&<p className="investment-price-warning" role="alert">
            Kontribusi investor belum tercatat, pembagian dividen belum dapat dihitung.</p>}
          <button type="submit" className="primary" disabled={busy||
            divAmount===null||contributions<=0||!hasTicker(divTicker)}>Simpan dividen</button>
        </form>
        <form className="card investment-ledger-card" onSubmit={e=>{
          e.preventDefault();if(!reinvestReady)return;
          void save(()=>api.investmentPoolReinvest({request_id:buyKey,ticker:buyTicker,
            date:buyDate,lots:lotCount!,price:unitPrice!,fee:fee!,
            included_in_opening:isHistorical&&historicalConfirmed,
            note:isHistorical?'Reinvestasi historis sudah dalam posisi awal':'Reinvestasi dividen gabungan'}),
            isHistorical?
              'Reinvestasi historis dicatat sebagai penggunaan dividen; total lot dan cost basis tetap.':
              'Reinvestasi baru menambah total lot dan memperbarui average buy.',()=>{
              setBuyKey(uid());setBuyLots('');setBuyPrice('');setBuyFee('0');
              setHistoricalConfirmed(false);
            });
        }}>
          <div className="kicker">04 · REINVEST</div><h3>Putar dividen menjadi saham</h3>
          <p>Catat pembelian dari dividen untuk portofolio gabungan. Jika pembelian sudah termasuk posisi awal, jangan menambah ulang lot dan average buy.</p>
          <div className="pooled-fields">
            <label>Ticker<select value={buyTicker} onChange={e=>setBuyTicker(e.target.value)}>
              {!holdings.length&&<option value="BMRI">BMRI</option>}
              {holdings.map(h=><option key={h.ticker} value={h.ticker}>{h.ticker}</option>)}
            </select></label>
            <label>{isHistorical?'Lot pembelian historis':'Lot tambahan'}<input required type="number" min="1" step="1" value={buyLots} onChange={e=>setBuyLots(e.target.value)}/></label>
            <label>Harga per lembar (Rp)<input required type="number" min="1" step="1"
              value={buyPrice} onChange={e=>setBuyPrice(e.target.value)}/></label>
            <label>Fee total (Rp)<input required type="number" min="0" step="1" value={buyFee} onChange={e=>setBuyFee(e.target.value)}/></label>
            <label>Tanggal<input required type="date" max={today()} value={buyDate} onChange={e=>setBuyDate(e.target.value)}/></label>
          </div>
          <p>Total dividen masuk: <strong>{rupiah(historicalDividendTotal)}</strong>.
            Dana dividen tersedia sampai {buyDate}: <strong>{rupiah(eligibleByTrade)}</strong>.
            Biaya pembelian: <strong>{cost===null?'—':rupiah(cost)}</strong>.</p>
          {isHistorical&&<label className="pooled-confirm">
            <input type="checkbox" checked={historicalConfirmed}
              onChange={e=>setHistoricalConfirmed(e.target.checked)}/>
            Saya konfirmasi pembelian {buyLots||'—'} lot {buyTicker} pada {buyDate}
            sudah termasuk dalam {holdingForBuy?.lots??'—'} lot dan average buy
            posisi awal per {openingAsOf}. Jangan tambah lot atau cost basis lagi.
          </label>}
          {isHistorical&&historicalConfirmed&&
            <p className="investment-form-note" role="status">
              Transaksi historis hanya mengurangi cash dividen dan dicatat di riwayat.
              Total lot dan average buy gabungan tetap, karena sudah mencakup pembelian ini.
            </p>}
          {cashAsOf&&buyDate<=cashAsOf&&
            <p className="investment-form-note">Kas pembelian lama sudah tercakup dalam snapshot RDN {cashAsOf}, sehingga tidak dikurangi dua kali.</p>}
          {!cashAsOf&&<p className="investment-form-note">
            Reinvestasi memakai kas dari dividen tercatat; saldo aktual tetap perlu dicocokkan ke broker.</p>}
          {reinvestProblem&&<p className="investment-price-warning" role="status">
            {reinvestProblem}</p>}
          <button type="submit" className="primary" disabled={busy||!reinvestReady||!hasTicker(buyTicker)}>Catat reinvestasi</button>
        </form>
      </div>
      <section className="card investment-ledger-card">
        <h3>Riwayat dividen dan reinvestasi</h3>
        {pool.dividends.map(d=><div className="pooled-event" key={'d'+d.id}>
          <strong>Dividen {d.ticker}</strong>
          <span>{d.date} · +{rupiah(d.amount)} neto</span>
          <small>{d.allocations.map(a=>a.investor+' '+rupiah(a.amount)).join(' · ')}</small>
        </div>)}
        {pool.reinvestments.map(b=><p className="pooled-event" key={'r'+b.id}><strong>
          {b.included_in_opening?'Reinvestasi historis (sudah dalam posisi awal)':'Reinvestasi '+b.ticker}</strong>
          <span>{b.date} · {b.lots} lot {b.ticker} · {rupiah(b.cost)} termasuk fee
            {b.included_in_opening?' · Tidak menambah lot/basis lagi':''}</span>
        </p>)}
        {!pool.dividends.length&&!pool.reinvestments.length&&<p>Belum ada dividen atau reinvestasi baru.</p>}
      </section>
      {pool.legacy_trades_unreconciled>0&&<p className="investment-price-warning" role="status">
        Ada {pool.legacy_trades_unreconciled} transaksi saham dari ledger lama yang belum direkonsiliasi.
        Nilainya tidak ditambahkan otomatis agar lot tidak terhitung ganda.</p>}
      <p className="investment-risk-note">{pool.disclaimer} Data internal, tanpa transaksi bursa otomatis.</p>
    </>}
  </section>;
}
