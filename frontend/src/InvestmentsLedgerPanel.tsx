import {useCallback,useEffect,useMemo,useState} from 'react';
import {ArrowDownToLine,Check,Plus,RefreshCw,Trash2} from 'lucide-react';
import {api} from './api';
import type {InvestmentLedger,InvestmentMarketDataStatus} from './types';

const money=(n:number)=>'Rp '+new Intl.NumberFormat('id-ID',{maximumFractionDigits:0}).format(n);
const moneyDecimal=(n:number)=>'Rp '+new Intl.NumberFormat('id-ID',{
  minimumFractionDigits:2,maximumFractionDigits:2
}).format(n);
const today=()=>{
  const d=new Date(),pad=(n:number)=>String(n).padStart(2,'0');
  return String(d.getFullYear())+'-'+pad(d.getMonth()+1)+'-'+pad(d.getDate());
};
const requestId=()=>crypto.randomUUID();
type Side='buy'|'sell';
type Direction='contribution'|'withdrawal';
type Allocation={participant_id:string;lots:string};

export default function InvestmentsLedgerPanel({onLedgerChange}:{onLedgerChange?:()=>void}){
  const [ledger,setLedger]=useState<InvestmentLedger|null>(null);
  const [marketStatus,setMarketStatus]=useState<InvestmentMarketDataStatus|null>(null);
  const [eodRefreshBusy,setEodRefreshBusy]=useState(false);
  const [loading,setLoading]=useState(true);
  const [busy,setBusy]=useState(false);
  const [error,setError]=useState('');
  const [notice,setNotice]=useState('');
  const [participantName,setParticipantName]=useState('');
  const [cashParticipant,setCashParticipant]=useState('');
  const [cashDirection,setCashDirection]=useState<Direction>('contribution');
  const [cashAmount,setCashAmount]=useState('');
  const [cashDate,setCashDate]=useState(today);
  const [cashNote,setCashNote]=useState('');
  const [cashKey,setCashKey]=useState(requestId);
  const [tradeSide,setTradeSide]=useState<Side>('buy');
  const [tradeTicker,setTradeTicker]=useState('');
  const [tradeDate,setTradeDate]=useState(today);
  const [tradeLots,setTradeLots]=useState('');
  const [tradePrice,setTradePrice]=useState('');
  const [tradeFee,setTradeFee]=useState('0');
  const [tradeNote,setTradeNote]=useState('');
  const [tradeKey,setTradeKey]=useState(requestId);
  const [allocations,setAllocations]=useState<Allocation[]>([{participant_id:'',lots:''}]);
  const [openingTicker,setOpeningTicker]=useState('');
  const [openingDate,setOpeningDate]=useState(today);
  const [openingLots,setOpeningLots]=useState('');
  const [openingAverage,setOpeningAverage]=useState('');
  const [openingNote,setOpeningNote]=useState('');
  const [openingKey,setOpeningKey]=useState(requestId);
  const [openingConfirmed,setOpeningConfirmed]=useState(false);
  const [openingAllocations,setOpeningAllocations]=useState<Allocation[]>([
    {participant_id:'',lots:''}
  ]);
  const [openingCashParticipant,setOpeningCashParticipant]=useState('');
  const [openingCashDate,setOpeningCashDate]=useState(today);
  const [openingCashAmount,setOpeningCashAmount]=useState('');
  const [openingCashNote,setOpeningCashNote]=useState('');
  const [openingCashKey,setOpeningCashKey]=useState(requestId);
  const [openingCashConfirmed,setOpeningCashConfirmed]=useState(false);
  const [quoteTicker,setQuoteTicker]=useState('');
  const [quotePrice,setQuotePrice]=useState('');
  const [quoteDate,setQuoteDate]=useState(today);
  const [correction,setCorrection]=useState<{
    type:'trade'|'cash'|'opening_position'|'opening_cash';id:number;label:string
  }|null>(null);
  const [correctionReason,setCorrectionReason]=useState('');
  const [correctionConfirmed,setCorrectionConfirmed]=useState(false);
  const load=useCallback(async()=>{
    const [next,quotes]=await Promise.all([
      api.investmentLedger(),api.investmentMarketDataStatus()
    ]);
    setMarketStatus(quotes);
    setLedger(next);
    if(next.overview.participants.length){
      setCashParticipant(prev=>prev||String(next.overview.participants[0].id));
      setOpeningCashParticipant(prev=>prev||String(next.overview.participants[0].id));
      setOpeningAllocations(prev=>prev.map((row,i)=>({
        ...row,participant_id:row.participant_id||
          (i===0?String(next.overview.participants[0].id):''),
      })));
      setAllocations(prev=>prev.map((row,i)=>({
        ...row,participant_id:row.participant_id|| (i===0?String(next.overview.participants[0].id):''),
      })));
    }
    return next;
  },[]);
  useEffect(()=>{
    let active=true;
    void load().catch(e=>{if(active)setError((e as Error).message)})
      .finally(()=>{if(active)setLoading(false)});
    return()=>{active=false};
  },[load]);
  const participants=ledger?.overview.participants??[];
  const openingPositions=ledger?.opening_positions??[];
  const openingCashRecords=ledger?.opening_cash??[];
  const openingAuditRecords=ledger?.opening_audit_events??[];
  const openingBackendReady=Boolean(ledger?.opening_positions&&ledger.opening_cash);
  const latestTrade=ledger?.trades[0]?.id??null;
  const latestCash=ledger?.cash_events.reduce<number|null>((max,c)=>
    max===null||c.id>max?c.id:max,null)??null;
  function beginCorrection(type:'trade'|'cash'|'opening_position'|'opening_cash',
    id:number,label:string){
    setCorrection({type,id,label});setCorrectionReason('');
    setCorrectionConfirmed(false);setError('');setNotice('');
  }
  async function submitCorrection(){
    if(!correction || !correctionConfirmed || correctionReason.trim().length<8)return;
    const action=correction;
    await perform(()=>{
      if(action.type==='trade') return api.reverseInvestmentTrade(action.id,correctionReason.trim());
      if(action.type==='cash') return api.reverseInvestmentCash(action.id,correctionReason.trim());
      if(action.type==='opening_position') return api.reverseInvestmentOpeningPosition(action.id,correctionReason.trim());
      return api.reverseInvestmentOpeningCash(action.id,correctionReason.trim());
    },
      'Record reversed and preserved in the audit history. Enter the corrected record.',()=>{
        setCorrection(null);setCorrectionReason('');setCorrectionConfirmed(false);
      });
  }
  const allocatedLots=allocations.reduce((sum,row)=>sum+(Number(row.lots)||0),0);
  const lotCount=Number(tradeLots);
  const allocationValid=Number.isInteger(lotCount)&&lotCount>0&&allocatedLots===lotCount&&
    allocations.every(a=>a.participant_id!==''&&Number.isInteger(Number(a.lots))&&Number(a.lots)>0)&&
    new Set(allocations.map(a=>a.participant_id)).size===allocations.length;
  const tickers=useMemo(()=>Array.from(new Set([
    ...(ledger?.trades??[]).map(t=>t.ticker),
    ...(ledger?.overview.holdings??[]).map(h=>h.ticker),
    ...openingPositions.map(o=>o.ticker),
  ])).sort(),[ledger]);
  const tickerGroups=useMemo(()=>{
    const groups=new Map<string,{ticker:string;lots:number;cost:number;
      market:number|null;unrealized:number|null;owners:{name:string;lots:number}[]}>();
    for(const holding of ledger?.overview.holdings??[]){
      const group=groups.get(holding.ticker)??{
        ticker:holding.ticker,lots:0,cost:0,market:0,unrealized:0,owners:[]
      };
      group.lots+=holding.lots;group.cost+=holding.cost_basis;
      group.market=group.market===null||holding.market_value===null?null:
        group.market+holding.market_value;
      group.unrealized=group.unrealized===null||holding.unrealized_pnl===null?null:
        group.unrealized+holding.unrealized_pnl;
      group.owners.push({name:holding.participant,lots:holding.lots});
      groups.set(holding.ticker,group);
    }
    return Array.from(groups.values()).sort((a,b)=>a.ticker.localeCompare(b.ticker));
  },[ledger]);
  async function perform(operation:()=>Promise<unknown>,success:string,after?:()=>void){
    if(busy)return;
    setBusy(true);setError('');setNotice('');
    try{
      await operation();await load();onLedgerChange?.();after?.();setNotice(success);
    }catch(e){setError((e as Error).message)}
    finally{setBusy(false)}
  }
  async function refreshEodQuotes(){
    if(eodRefreshBusy||!marketStatus?.key_configured||
       !marketStatus.licensed_vendor_entitlement_confirmed)return;
    setEodRefreshBusy(true);
    setError('');setNotice('');
    try{
      const result=await api.refreshInvestmentEod();
      await load();
      setNotice('EOD refresh: '+result.attempted+' tickers requested, '+
        result.updated+' updated, '+result.unchanged+' unchanged, '+
        result.skipped+' skipped, '+result.failed+' failed. '+
        'Prices remain end-of-day, not real-time.');
    }catch(e){setError((e as Error).message)}
    finally{setEodRefreshBusy(false)}
  }
  const openingAllocatedLots=openingAllocations.reduce((sum,row)=>sum+
    (Number(row.lots)||0),0);
  const openingLotsValue=Number(openingLots);
  const openingAllocationValid=Number.isSafeInteger(openingLotsValue)&&
    openingLotsValue>0&&openingLotsValue<=100_000&&
    openingAllocatedLots===openingLotsValue &&
    openingAllocations.length<=100&&
    openingAllocations.every(a=>a.participant_id!==''&&
      Number.isSafeInteger(Number(a.lots))&&Number(a.lots)>0)&&
    new Set(openingAllocations.map(a=>a.participant_id)).size===openingAllocations.length;
  const openingAverageValid=/^(?:\d+)(?:\.\d{1,2})?$/.test(openingAverage.trim())&&
    Number(openingAverage)>0&&Number(openingAverage)<=1_000_000_000_000;
  const openingCostPreview=openingAverageValid&&openingAllocationValid?
    Math.round(openingLotsValue*100*Number(openingAverage)):0;
  const openingPositionValid=openingConfirmed&&openingAllocationValid&&
    openingAverageValid&&Number.isSafeInteger(openingCostPreview)&&
    openingCostPreview>0&&openingCostPreview<=1_000_000_000_000&&
    /^[A-Z0-9]{2,8}$/.test(openingTicker.trim().toUpperCase())&&
    !!openingDate&&openingDate<=today()&&participants.length>0;
  const openingCashValue=Number(openingCashAmount);
  const openingCashValid=openingCashConfirmed&&!!openingCashParticipant&&
    openingCashAmount.trim()!==''&&Number.isSafeInteger(openingCashValue)&&
    openingCashValue>=0&&openingCashValue<=1_000_000_000_000&&
    !!openingCashDate&&openingCashDate<=today();
  const cashValid=!!cashParticipant&&!!cashDate&&Number.isSafeInteger(Number(cashAmount))&&
    Number(cashAmount)>0&&Number(cashAmount)<=1_000_000_000_000;
  const tradeValid=participants.length>0&&!!tradeDate&&
    /^[A-Z0-9]{2,8}$/.test(tradeTicker.trim().toUpperCase())&&
    Number.isSafeInteger(Number(tradePrice))&&Number(tradePrice)>0&&
    Number.isSafeInteger(Number(tradeFee))&&Number(tradeFee)>=0&&allocationValid;

  return <section className="investment-ledger-section" aria-label="Internal investment ledger">
    <header className="investment-ledger-heading">
      <div><div className="kicker">PORTFOLIO LEDGER · MANUAL INTERNAL RECORDS</div>
        <h2>Investors &amp; holdings</h2>
        <p>Separate every investor's virtual cash, lots, cost basis and profit/loss.</p></div>
      <div className="investment-ledger-actions">
        <button className="secondary" disabled={busy||loading} onClick={()=>void perform(()=>load(),'Portfolio refreshed.')}>
          <RefreshCw size={16}/> Refresh
        </button>
        <a className="primary investment-export-link" href="/api/investments/report.xlsx">
          <ArrowDownToLine size={16}/> Export Excel
        </a>
      </div>
    </header>
    {loading&&<p role="status">Loading the internal ledger…</p>}
    {error&&<p className="gmail-error" role="alert">{error}</p>}
    {notice&&<p className="investment-saved" role="status">{notice}</p>}
    {ledger&&<>
      {!openingBackendReady&&<p className="investment-price-warning" role="status">
        The Rust API is still running an older investment schema. Restart the Pennyglide
        backend to enable opening positions and opening brokerage cash.
      </p>}
      <section className="investment-market-status" aria-label="Market data connection status">
        <div>
          <strong>{marketStatus?.connection_status==='configured' ?
            'Market data: EOD provider configured' : 'Market data: manual only'}</strong>
          <p>{marketStatus?.connection_status==='configured'?
            'Only held IDX tickers are refreshed. Prices are daily closes, not live. Vendor rights and quote dates must remain valid.':
            'No external data feed is active. Manual quotes remain the source of valuations until licensed API access is configured.'}</p>
          {marketStatus?.refresh_mode==='daily_eod_catchup'&&
            <p>Automatic EOD checking runs on weekdays while Rust is running: previous close when starting in the morning, today's close after 18:00 WIB.</p>}
          {marketStatus?.connection_status==='configured'&&
            <button type="button" className="secondary investment-eod-refresh"
              disabled={busy||eodRefreshBusy||marketStatus.total_held_symbols===0}
              onClick={()=>void refreshEodQuotes()}>
              <RefreshCw size={15}/>{eodRefreshBusy?'Refreshing EOD…':'Refresh EOD prices'}
            </button>}
        </div>
        <div className="investment-market-status-symbols">
          {marketStatus?.symbols.length===0?<span>No current holdings</span>:
            marketStatus?.symbols.map(item=><span key={item.ticker}>
              {item.ticker} · {item.quote_as_of??'No quote'} ·
              {item.source==='api_co_id'?'Provider EOD':item.source??'Unpriced'}
              {item.stale?' · stale':''}
            </span>)}
        </div>
      </section>
      <div className="investment-metric-grid">
        <article className="card investment-metric"><span>Virtual cash</span>
          <strong>{money(ledger.overview.cash_total)}</strong></article>
        <article className="card investment-metric"><span>Remaining cost basis</span>
          <strong>{money(ledger.overview.cost_basis_total)}</strong></article>
        <article className="card investment-metric"><span>Market value (dated quotes)</span>
          <strong>{ledger.overview.market_value===null?'N/A':money(ledger.overview.market_value)}</strong></article>
        <article className="card investment-metric"><span>Realized P/L</span>
          <strong className={ledger.overview.realized_pnl>=0?'positive':'negative'}>{money(ledger.overview.realized_pnl)}</strong></article>
      </div>
      {marketStatus?.symbols.some(symbol=>symbol.stale)&&
        <p className="investment-price-warning">
          At least one held ticker has a quote older than 7 days. Reported P/L uses historical dated prices, not current market values.
        </p>}
      {ledger.overview.unpriced_tickers.length>0&&<p className="investment-price-warning">
        No manual price for {ledger.overview.unpriced_tickers.join(', ')}. Market value and unrealized P/L remain unavailable until priced.
      </p>}
      <section className="card investment-ledger-card">
        <h3>Ownership by investor</h3>
        <div className="investment-table-wrap"><table className="investment-table">
          <thead><tr><th>Investor</th><th>Virtual cash</th><th>Cost basis</th>
            <th>Market value</th><th>Unrealized P/L</th><th>Realized P/L</th><th>Total equity</th></tr></thead>
          <tbody>{participants.map(p=><tr key={p.id}>
            <td><strong>{p.name}</strong></td><td>{money(p.cash_balance)}</td>
            <td>{money(p.remaining_cost_basis)}</td>
            <td>{p.market_value===null?'N/A':money(p.market_value)}</td>
            <td>{p.unrealized_pnl===null?'N/A':money(p.unrealized_pnl)}</td>
            <td>{money(p.realized_pnl)}</td>
            <td>{p.total_equity===null?'N/A':money(p.total_equity)}</td>
          </tr>)}</tbody>
        </table></div>
        {participants.length===0&&<p className="investment-form-note">Add the first investor to begin.</p>}
      </section>
      <section className="card investment-ledger-card">
        <h3>Company-level ownership</h3>
        {tickerGroups.length===0?<p className="investment-form-note">No pooled stock positions recorded yet.</p>:
          tickerGroups.map(group=><div className="investment-ticker-group" key={group.ticker}>
            <div className="investment-ticker-title">
              <strong>{group.ticker} · {group.lots} total lots</strong>
              <span>Cost basis {money(group.cost)} · Market value {group.market===null?'N/A':money(group.market)}</span>
            </div>
            <div className="investment-trade-parts">
              {group.owners.map(owner=><span key={owner.name}>{owner.name}: {owner.lots} lots
                {' · '+(group.lots>0?(owner.lots/group.lots*100).toFixed(1):'0')+'% virtual allocation'}
              </span>)}
            </div>
          </div>)}
      </section>
      <section className="card investment-ledger-card">
        <h3>Stock positions and lot ownership</h3>
        <div className="investment-table-wrap"><table className="investment-table">
          <thead><tr><th>Investor</th><th>Ticker</th><th>Lots</th><th>Shares</th>
            <th>Avg buy*</th><th>Cost basis</th><th>Quote/share</th><th>Unrealized P/L</th><th>Quote date</th><th>Price source</th></tr></thead>
          <tbody>{ledger.overview.holdings.map(h=><tr key={String(h.participant_id)+'-'+h.ticker}>
            <td>{h.participant}</td><td><strong>{h.ticker}</strong></td>
            <td>{h.lots}</td><td>{h.shares}</td><td>{moneyDecimal(h.average_price)}</td>
            <td>{money(h.cost_basis)}</td>
            <td>{h.quote===null?'N/A':money(h.quote)}</td>
            <td>{h.unrealized_pnl===null?'N/A':money(h.unrealized_pnl)}</td>
            <td>{h.quote_date??'Unpriced'}</td>
            <td>{h.quote_source==='api_co_id'?'API EOD':h.quote_source??'Unpriced'}</td>
          </tr>)}</tbody>
        </table></div>
        {ledger.overview.holdings.length===0&&<p className="investment-form-note">No holdings yet. Record virtual capital and a buy trade.</p>}
        <small className="investment-form-note">*Average price is display-only; the ledger uses exact integer rupiah cost basis including fees.</small>
      </section>

      <section className="investment-opening-block" aria-label="Opening portfolio snapshots">
        <div className="investment-opening-heading">
          <div><div className="kicker">EXISTING POSITIONS · INITIAL BASELINE</div>
            <h3>Opening portfolio position</h3></div>
          <p>Enter stock and remaining brokerage cash already held before Pennyglide.
            This is a dated opening snapshot—not a new buy, a deposit or a personal expense.
            Reconcile totals against your brokerage statement before saving.</p>
        </div>
        <div className="investment-form-grid">
          <form className="card investment-ledger-card investment-opening-stock" onSubmit={e=>{
            e.preventDefault();
            if(!openingPositionValid)return;
            void perform(()=>api.investmentOpeningPosition({
              request_id:openingKey,ticker:openingTicker.trim().toUpperCase(),
              date:openingDate,lots:Number(openingLots),average_buy:openingAverage.trim(),
              note:openingNote.trim(),
              allocations:openingAllocations.map(a=>({
                participant_id:Number(a.participant_id),lots:Number(a.lots)
              })),
            }),'Opening stock position recorded without a cash debit.',()=>{
              setOpeningKey(requestId());setOpeningTicker('');setOpeningLots('');
              setOpeningAverage('');setOpeningNote('');setOpeningConfirmed(false);
              setOpeningAllocations([{participant_id:participants[0]?String(participants[0].id):'',lots:''}]);
            });
          }}>
            <h3>Record existing stock holdings</h3>
            <p>One snapshot per ticker, before its first trade in this ledger.
              Enter total lots and your broker's average buy in IDR per share (maximum two decimals).
              Allocate full lots to investors; no trade or fee is fabricated.</p>
            <div className="investment-trade-fields">
              <label>IDX ticker<input required maxLength={8} placeholder="BBCA"
                value={openingTicker} onChange={e=>setOpeningTicker(e.target.value.toUpperCase())}/></label>
              <label>Position date<input required type="date" max={today()} value={openingDate}
                onChange={e=>setOpeningDate(e.target.value)}/></label>
              <label>Total existing lots<input required type="number" step="1" min="1" max="100000"
                value={openingLots} onChange={e=>setOpeningLots(e.target.value)}/></label>
              <label>Average buy (IDR/share)<input required type="text" inputMode="decimal"
                placeholder="4321.25" value={openingAverage}
                onChange={e=>setOpeningAverage(e.target.value)}/></label>
            </div>
            <div className="investment-allocation-heading">
              <h4>Virtual opening ownership</h4>
              <span className={openingAllocationValid?'allocation-balanced':'allocation-unbalanced'}>
                {openingAllocatedLots} / {openingLots||'0'} lots allocated
              </span>
            </div>
            <div className="investment-allocation-list">
              {openingAllocations.map((row,index)=><div className="investment-allocation-row" key={index}>
                <label>Investor<select value={row.participant_id}
                    onChange={e=>setOpeningAllocations(rows=>rows.map((r,i)=>i===index?
                      {...r,participant_id:e.target.value}:r))}>
                    <option value="">Choose investor</option>
                    {participants.map(person=><option value={person.id} key={person.id}>{person.name}</option>)}
                  </select></label>
                <label>Lots<input type="number" min="1" step="1" value={row.lots}
                  onChange={e=>setOpeningAllocations(rows=>rows.map((r,i)=>i===index?
                    {...r,lots:e.target.value}:r))}/></label>
                <button type="button" className="secondary investment-remove"
                  disabled={busy||openingAllocations.length===1}
                  aria-label={'Remove opening ownership allocation '+(index+1)}
                  onClick={()=>setOpeningAllocations(rows=>rows.filter((_,i)=>i!==index))}>
                  <Trash2 size={16}/>
                </button>
              </div>)}
            </div>
            <button type="button" className="secondary investment-add-allocation"
              disabled={busy||participants.length===0||openingAllocations.length>=participants.length}
              onClick={()=>setOpeningAllocations(rows=>[...rows,{participant_id:'',lots:''}])}>
              <Plus size={16}/> Add investor allocation
            </button>
            <p className="investment-opening-preview" role="status">
              Estimated total opening basis: {openingCostPreview>0?money(openingCostPreview):'—'}
              <small>Authoritative basis is calculated in integer rupiah by the backend.</small>
            </p>
            <label>Note (optional)<input maxLength={200} value={openingNote}
              onChange={e=>setOpeningNote(e.target.value)}
              placeholder="Reference to dated brokerage statement"/></label>
            <label className="investment-correction-checkbox">
              <input type="checkbox" checked={openingConfirmed}
                onChange={e=>setOpeningConfirmed(e.target.checked)}/>
              I verified total lots, average buy and each investor's allocation.
              This opening balance is not a new purchase.
            </label>
            <button type="submit" className="primary" disabled={busy||!openingBackendReady||!openingPositionValid}>
              <Check size={16}/> Save opening position
            </button>
          </form>
          <form className="card investment-ledger-card investment-opening-cash" onSubmit={e=>{
            e.preventDefault();
            if(!openingCashValid)return;
            void perform(()=>api.investmentOpeningCash({
              request_id:openingCashKey,participant_id:Number(openingCashParticipant),
              date:openingCashDate,amount:Number(openingCashAmount),
              note:openingCashNote.trim(),
            }),'Opening brokerage cash recorded without a capital contribution.',()=>{
              setOpeningCashKey(requestId());setOpeningCashAmount('');
              setOpeningCashNote('');setOpeningCashConfirmed(false);
            });
          }}>
            <h3>Record opening brokerage cash</h3>
            <p>Remaining cash held at the broker (RDN) when tracking begins,
              allocated internally to one investor. Record only before that investor's
              capital movements or trades. A zero balance can be explicitly recorded.</p>
            <label>Investor<select required value={openingCashParticipant}
              onChange={e=>setOpeningCashParticipant(e.target.value)}>
              <option value="">Choose investor</option>
              {participants.map(person=><option key={person.id} value={person.id}>{person.name}</option>)}
            </select></label>
            <div className="investment-form-row">
              <label>Broker cash (IDR)<input required type="number" min="0" max="1000000000000" step="1"
                value={openingCashAmount} onChange={e=>setOpeningCashAmount(e.target.value)}/></label>
              <label>As-of date<input required type="date" max={today()} value={openingCashDate}
                onChange={e=>setOpeningCashDate(e.target.value)}/></label>
            </div>
            <label>Note (optional)<input maxLength={200} value={openingCashNote}
              onChange={e=>setOpeningCashNote(e.target.value)}
              placeholder="Opening cash from broker statement"/></label>
            <label className="investment-correction-checkbox">
              <input type="checkbox" checked={openingCashConfirmed}
                onChange={e=>setOpeningCashConfirmed(e.target.checked)}/>
              I verified this is existing brokerage cash, not a new capital deposit.
            </label>
            <button type="submit" className="primary" disabled={busy||!openingBackendReady||!openingCashValid}>
              <Check size={16}/> Save opening cash
            </button>
          </form>
        </div>
        <section className="card investment-ledger-card" aria-label="Existing stock opening records">
          <h3>Opening stock snapshots</h3>
          {openingPositions.map(item=><div className="investment-history-row" key={item.id}>
            <div className="investment-history-heading">
              <strong>{item.ticker} · {item.lots} lots · {money(item.cost_basis)} opening basis</strong>
              <span>{item.date} · average buy {moneyDecimal(item.average_buy)} / share</span>
            </div>
            <div className="investment-trade-parts">
              {item.allocations.map(a=><span key={a.participant_id}>
                {a.participant}: {a.lots} lots · {money(a.cost_basis)} basis
              </span>)}
            </div>
            {item.note&&<p>{item.note}</p>}
            <button type="button" className="secondary investment-correction-action"
              disabled={busy||ledger.trades.some(t=>t.ticker===item.ticker)}
              title={ledger.trades.some(t=>t.ticker===item.ticker)?
                'Reverse subsequent active trades for this ticker before correcting its opening position':undefined}
              onClick={()=>beginCorrection('opening_position',item.id,
                'Opening '+item.ticker+' · '+item.lots+' lots')}>
              Correct opening position
            </button>
          </div>)}
          {openingPositions.length===0&&
            <p className="investment-form-note">No opening stocks recorded. Only use this for positions held before using Pennyglide.</p>}
        </section>
        <section className="card investment-ledger-card" aria-label="Existing brokerage cash snapshots">
          <h3>Opening brokerage cash snapshots</h3>
          {openingCashRecords.map(item=><div className="investment-history-row" key={item.id}>
            <div className="investment-history-heading">
              <strong>{item.participant} · {money(item.amount)}</strong>
              <span>{item.date} · {item.note||'Opening RDN cash'}</span>
            </div>
            <button type="button" className="secondary investment-correction-action"
              disabled={busy||ledger.cash_events.some(c=>c.participant_id===item.participant_id)||
                ledger.trades.some(t=>t.allocations.some(a=>a.participant_id===item.participant_id))}
              onClick={()=>beginCorrection('opening_cash',item.id,
                'Opening cash · '+item.participant+' · '+money(item.amount))}>
              Correct opening cash
            </button>
          </div>)}
          {openingCashRecords.length===0&&
            <p className="investment-form-note">No opening brokerage cash balances recorded.</p>}
        </section>
      </section>

      <div className="investment-form-grid">
        <form className="card investment-ledger-card" onSubmit={e=>{
          e.preventDefault();void perform(()=>api.investmentParticipant(participantName.trim()),
            'Investor added.',()=>setParticipantName(''));
        }}>
          <h3>1 · Add investor</h3><p>Use an alias rather than storing private identity numbers.</p>
          <label>Investor alias
            <input required minLength={2} maxLength={70} value={participantName}
              placeholder="Investor A" onChange={e=>setParticipantName(e.target.value)}/>
          </label>
          <button type="submit" className="primary" disabled={busy||participantName.trim().length<2}>
            <Plus size={16}/> Add investor
          </button>
        </form>
        <form className="card investment-ledger-card" onSubmit={e=>{
          e.preventDefault();void perform(()=>api.investmentCash({
            request_id:cashKey,participant_id:Number(cashParticipant),direction:cashDirection,
            amount:Number(cashAmount),date:cashDate,note:cashNote.trim()
          }),'Internal cash record saved.',()=>{
            setCashKey(requestId());setCashAmount('');setCashNote('');
          });
        }}>
          <h3>2 · Record capital</h3><p>Internal bookkeeping only, not a transfer or proof of funds.</p>
          <div className="investment-form-row">
            <label>Investor<select value={cashParticipant} onChange={e=>setCashParticipant(e.target.value)}>
              <option value="">Choose investor</option>
              {participants.map(p=><option key={p.id} value={p.id}>{p.name}</option>)}
            </select></label>
            <label>Type<select value={cashDirection} onChange={e=>setCashDirection(e.target.value as Direction)}>
              <option value="contribution">Contribution (+)</option>
              <option value="withdrawal">Withdrawal (−)</option>
            </select></label>
          </div>
          <div className="investment-form-row">
            <label>Amount (IDR)<input type="number" min="1" step="1" required value={cashAmount}
              onChange={e=>setCashAmount(e.target.value)}/></label>
            <label>Date<input type="date" max={today()} required value={cashDate}
              onChange={e=>setCashDate(e.target.value)}/></label>
          </div>
          <label>Note (optional)<input maxLength={200} value={cashNote}
            onChange={e=>setCashNote(e.target.value)}/></label>
          <button type="submit" className="primary" disabled={busy||!cashValid}>
            <Check size={16}/> Record movement
          </button>
        </form>
      </div>

      <form className="card investment-ledger-card investment-trade-form" onSubmit={e=>{
        e.preventDefault();void perform(()=>api.investmentTrade({
          request_id:tradeKey,side:tradeSide,ticker:tradeTicker.trim().toUpperCase(),
          date:tradeDate,lots:Number(tradeLots),price:Number(tradePrice),
          fee:Number(tradeFee),note:tradeNote.trim(),
          allocations:allocations.map(a=>({
            participant_id:Number(a.participant_id),lots:Number(a.lots)
          })),
        }),'Allocated trade recorded.',()=>{
          setTradeKey(requestId());setTradeLots('');setTradePrice('');
          setTradeFee('0');setTradeNote('');
          setAllocations([{participant_id:participants[0]?String(participants[0].id):'',lots:''}]);
        });
      }}>
        <h3>3 · Allocated stock transaction</h3>
        <p>Record buy/sell transactions in chronological order. Participant lots must match total lots, and each participant must own enough cash or shares.</p>
        <div className="investment-trade-fields">
          <label>Side<select value={tradeSide} onChange={e=>setTradeSide(e.target.value as Side)}>
            <option value="buy">Buy</option><option value="sell">Sell</option>
          </select></label>
          <label>IDX ticker<input required maxLength={8} placeholder="BBCA" value={tradeTicker}
            onChange={e=>setTradeTicker(e.target.value.toUpperCase())}/></label>
          <label>Date<input required type="date" max={today()} value={tradeDate}
            onChange={e=>setTradeDate(e.target.value)}/></label>
          <label>Total lots<input required type="number" min="1" max="100000" step="1" value={tradeLots}
            onChange={e=>setTradeLots(e.target.value)}/></label>
          <label>Price/share (IDR)<input required type="number" min="1" step="1" value={tradePrice}
            onChange={e=>setTradePrice(e.target.value)}/></label>
          <label>Broker fee (IDR)<input required type="number" min="0" step="1" value={tradeFee}
            onChange={e=>setTradeFee(e.target.value)}/></label>
        </div>
        <div className="investment-allocation-heading">
          <h4>Ownership allocation</h4>
          <span className={allocationValid?'allocation-balanced':'allocation-unbalanced'}>
            {allocatedLots} / {tradeLots||'0'} lots allocated
          </span>
        </div>
        <div className="investment-allocation-list">
          {allocations.map((row,index)=><div className="investment-allocation-row" key={index}>
            <label>Investor<select value={row.participant_id}
              onChange={e=>setAllocations(rows=>rows.map((r,i)=>i===index?
                {...r,participant_id:e.target.value}:r))}>
              <option value="">Choose investor</option>
              {participants.map(p=><option key={p.id} value={p.id}>{p.name}</option>)}
            </select></label>
            <label>Lots<input type="number" min="1" step="1" value={row.lots}
              onChange={e=>setAllocations(rows=>rows.map((r,i)=>i===index?
                {...r,lots:e.target.value}:r))}/></label>
            <button type="button" className="secondary investment-remove"
              aria-label={'Remove investor allocation '+String(index+1)}
              disabled={busy||allocations.length===1} onClick={()=>setAllocations(rows=>
                rows.filter((_,i)=>i!==index))}><Trash2 size={16}/></button>
          </div>)}
        </div>
        <button type="button" className="secondary investment-add-allocation"
          disabled={busy||participants.length===0||allocations.length>=participants.length}
          onClick={()=>setAllocations(rows=>[...rows,{participant_id:'',lots:''}])}>
          <Plus size={16}/> Add investor allocation
        </button>
        <label>Trade note (optional)<input maxLength={200} value={tradeNote}
          placeholder="Sanitized broker confirmation reference"
          onChange={e=>setTradeNote(e.target.value)}/></label>
        <button type="submit" className="primary" disabled={busy||!tradeValid}>
          <Check size={16}/> Record allocated {tradeSide}
        </button>
      </form>
      <form className="card investment-ledger-card investment-quote-form" onSubmit={e=>{
        e.preventDefault();void perform(()=>api.investmentQuote({
          ticker:quoteTicker,price:Number(quotePrice),as_of:quoteDate
        }),'Manual market price recorded. This is not a live quote.',()=>setQuotePrice(''));
      }}>
        <h3>4 · Manual market reference</h3>
        <p>Quotes are entered by you—not sourced live from IDX or Ajaib. Record a reliable price and date.</p>
        <div className="investment-trade-fields">
          <label>Ticker<select value={quoteTicker} onChange={e=>setQuoteTicker(e.target.value)}>
            <option value="">Choose ticker</option>
            {tickers.map(t=><option key={t} value={t}>{t}</option>)}
          </select></label>
          <label>Price/share (IDR)<input required type="number" min="1" step="1"
            value={quotePrice} onChange={e=>setQuotePrice(e.target.value)}/></label>
          <label>Quote date<input required type="date" max={today()}
            value={quoteDate} onChange={e=>setQuoteDate(e.target.value)}/></label>
        </div>
        <button type="submit" className="primary" disabled={busy||!quoteTicker||
          !Number.isSafeInteger(Number(quotePrice))||Number(quotePrice)<=0}>
          <Check size={16}/> Save manual price
        </button>
      </form>
      <section className="card investment-ledger-card" aria-label="Trade history">
        <h3>Trade &amp; allocation history</h3>
        {ledger.trades.map(t=><div className="investment-history-row" key={t.id}>
          <div className="investment-history-heading">
            <strong>{t.side==='buy'?'BUY':'SELL'} · {t.ticker} · {t.lots} lots</strong>
            <span>{t.date} · {money(t.price)} per share · Fee {money(t.fee)}</span>
          </div>
          {t.id===latestTrade && <button type="button" className="secondary investment-correction-action"
            disabled={busy} onClick={()=>beginCorrection('trade',t.id,
              String(t.side==='buy'?'BUY':'SELL')+' '+t.ticker+' · '+t.lots+' lot')}>
            Correct last trade
          </button>}
          <div className="investment-trade-parts">
            {t.allocations.map(a=><span key={a.participant_id}>
              {a.participant}: {a.lots} lots{t.side==='sell'?' · realized '+money(a.realized_pnl):''}
            </span>)}
          </div>
        </div>)}
        {ledger.trades.length===0&&<p className="investment-form-note">No trades recorded yet.</p>}
      </section>
      <section className="card investment-ledger-card" aria-label="Capital history">
        <h3>Capital contributions &amp; withdrawals</h3>
        <div className="investment-table-wrap"><table className="investment-table">
          <thead><tr><th>Date</th><th>Investor</th><th>Movement</th><th>Amount</th><th>Note</th><th>Correction</th></tr></thead>
          <tbody>{ledger.cash_events.map(c=><tr key={c.id}>
            <td>{c.date}</td><td>{c.participant}</td>
            <td>{c.direction==='contribution'?'Contribution':'Withdrawal'}</td>
            <td>{c.direction==='contribution'?'+':'−'}{money(c.amount)}</td>
            <td>{c.note||'—'}</td>
            <td>{c.id===latestCash && <button type="button" className="secondary investment-correction-action"
              disabled={busy} onClick={()=>beginCorrection('cash',c.id,
                c.participant+' · '+money(c.amount))}>
              Correct
            </button>}</td>
          </tr>)}</tbody>
        </table></div>
        {ledger.cash_events.length===0&&<p className="investment-form-note">No capital movements recorded.</p>}
      </section>
      {correction && <form className="card investment-ledger-card investment-correction-form"
        aria-label="Confirm audited correction" onSubmit={e=>{e.preventDefault();void submitCorrection()}}>
        <h3>Reverse the {correction.type==='trade'?'latest trade':
          correction.type==='cash'?'latest cash movement':
          correction.type==='opening_position'?'opening stock snapshot':'opening cash snapshot'}</h3>
        <p><strong>{correction.label}</strong> · This preserves the original record and writes a dated audit event.
          The transaction will no longer contribute to current balances. Re-enter corrected data afterward.
          Later records must be reversed first if they depend on this one.</p>
        <label>Reason for correction (required)
          <textarea value={correctionReason} minLength={8} maxLength={240} rows={3}
            onChange={e=>setCorrectionReason(e.target.value)}
            placeholder="Explain the incorrect lot, price, allocation or cash entry…" required/>
        </label>
        <label className="investment-correction-checkbox">
          <input type="checkbox" checked={correctionConfirmed}
            onChange={e=>setCorrectionConfirmed(e.target.checked)}/>
          I have checked the transaction and understand the reversal recalculates the ledger.
        </label>
        <div className="investment-correction-buttons">
          <button type="submit" className="primary" disabled={busy||!correctionConfirmed||
            correctionReason.trim().length<8}>Confirm reversal and audit</button>
          <button type="button" className="secondary" disabled={busy} onClick={()=>
            setCorrection(null)}>Cancel</button>
        </div>
      </form>}
      <section className="card investment-ledger-card">
        <h3>Correction audit trail</h3>
        <p>Reversed entries remain in the local database. Each event records the reason and original snapshot.</p>
        <div className="investment-table-wrap"><table className="investment-table">
          <thead><tr><th>UTC timestamp</th><th>Action</th><th>Original ID</th><th>Reason</th></tr></thead>
          <tbody>{ledger.audit_events.map(a=><tr key={'trade-'+a.id}>
            <td>{a.recorded_at}</td><td>{a.event_type==='reverse_trade'?'Reverse trade':'Reverse cash'}</td>
            <td>{a.target_id}</td><td>{a.reason}</td>
          </tr>)}{openingAuditRecords.map(a=><tr key={'opening-'+a.id}>
            <td>{a.recorded_at}</td><td>{a.event_type==='reverse_opening_position'?
              'Reverse opening position':'Reverse opening cash'}</td>
            <td>{a.target_id}</td><td>{a.reason}</td>
          </tr>)}</tbody>
        </table></div>
        {ledger.audit_events.length===0&&openingAuditRecords.length===0&&
          <p className="investment-form-note">No corrections recorded.</p>}
      </section>
      <p className="investment-ledger-disclaimer">
        Internal accounting and manual valuation only. This is not an official Ajaib statement,
        trade execution, real-time data feed, legal ownership certificate or authorization to
        manage third-party funds. Personal finance balances are intentionally separate.
      </p>
    </>}
  </section>;
}
