import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { CSSProperties, ReactNode } from 'react';
import { flushSync } from 'react-dom';
import {
  Activity, ArrowDownToLine, ArrowRight, BarChart3, Check,
  ChevronRight, CircleHelp, CreditCard, Home, Menu, Moon, Plus, RefreshCw,
  SlidersHorizontal, Sun, Target, TrendingUp, X,
} from 'lucide-react';
import { api } from './api';
import InvestmentsLedgerPanel from './InvestmentsLedgerPanel';
import {useLanguage} from './localization';
import type { Dashboard, Drawer, GmailCandidate, GmailStatus, GmailSyncSummary, Goal, InvestmentBrokerAccount, InvestmentBrokerCatalogue, InvestmentModulePreference, Page, Report, Scenario, Simulation, Transaction } from './types';

const currency = (n: number) => `Rp ${new Intl.NumberFormat('id-ID', { maximumFractionDigits: 0 }).format(n)}`;
const compact = (n: number) => n >= 1_000_000 ? `Rp ${(n / 1_000_000).toFixed(n % 1_000_000 === 0 ? 0 : 1)}m` : currency(n);
const monthLabel = (value: string) => /^\d{4}-\d{2}$/.test(value) ? new Intl.DateTimeFormat('en-US', { month: 'short' }).format(new Date(Number(value.slice(0, 4)), Number(value.slice(5)) - 1, 1)).toUpperCase() : value.slice(0, 3).toUpperCase();
const gmailDiagnosticLabels: Record<string, string> = {
  sender_mismatch: 'Sender did not match the verified allowlist',
  missing_mime_body: 'No readable email text or HTML body',
  unsupported_status: 'Success status not recognized',
  unsupported_format: 'Notification type not yet supported',
  unsupported_payment_format: 'Payment notice without recognized QRIS details',
  unsupported_transfer_format: 'Transfer notice format not recognized',
  unsupported_income_format: 'Incoming credit format not recognized',
  missing_merchant: 'Recipient or merchant field not found',
  invalid_merchant: 'Recipient contains an unsafe identifier',
  missing_amount: 'Transaction amount missing or ambiguous',
  invalid_message_id: 'Invalid Gmail message identifier',
};
const categoryOptions = ['Food & drinks', 'Groceries', 'Transport', 'Parking', 'Subscriptions', 'Membership', 'Shopping', 'Bills', 'Utilities', 'Income', 'Transfer', 'Investment', 'Other'];
const nav: { page: Page; icon: typeof Home; short: string }[] = [
  { page: 'Dashboard', icon: Home, short: 'Home' },
  { page: 'Transactions', icon: Activity, short: 'Activity' },
  { page: 'Simulator', icon: CreditCard, short: 'Plan' },
  { page: 'Goals', icon: Target, short: 'Goals' },
  { page: 'Investments', icon: TrendingUp, short: 'Invest' },
  { page: 'Reports', icon: BarChart3, short: 'Reports' },
];

const asset = (name: string) => '/figma/' + name + '.svg';
const desktopIcons: Record<Page, string> = {
  Dashboard: 'icon-home', Transactions: 'icon-activity', Simulator: 'icon-plan',
  Goals: 'icon-goals', Investments: 'icon-reports', Reports: 'icon-reports',
};
const mobileIcons: Record<Page, string> = {
  Dashboard: 'mobile-icon-home', Transactions: 'mobile-icon-activity',
  Simulator: 'mobile-icon-plan', Goals: 'mobile-icon-goals', Investments: 'icon-reports', Reports: 'icon-reports',
};
const mobilePages: Page[] = ['Dashboard', 'Transactions', 'Investments', 'Goals', 'Simulator'];
const todayLocal = () => {
  const date = new Date();
  const pad = (v: number) => String(v).padStart(2,'0');
  return String(date.getFullYear())+'-'+pad(date.getMonth()+1)+'-'+pad(date.getDate());
};

type Theme = 'light' | 'dark';
type TransitionDocument = Document & { startViewTransition?: (callback: () => void) => { ready: Promise<void> } };

function wavePolygon(progress: number, fromRight: boolean): string {
  const width = window.innerWidth;
  const height = window.innerHeight;
  const amplitude = Math.min(30, Math.max(16, width * 0.018));
  const overscan = amplitude + 38;
  const edge = fromRight
    ? width + overscan - (width + overscan * 2) * progress
    : -overscan + (width + overscan * 2) * progress;
  const points: string[] = [];
  // Sample the wave along the screen so every intermediate frame has matching vertices.
  for (let i = 0; i <= 28; i++) {
    const vertical = i / 28;
    const y = height * vertical;
    const phase = progress * Math.PI * 0.75;
    const wave = Math.sin(vertical * Math.PI * 3.5 + phase) * amplitude * 0.72
      + Math.sin(vertical * Math.PI * 7 - phase * 0.55) * amplitude * 0.28;
    points.push(`${(edge + wave).toFixed(1)}px ${y.toFixed(1)}px`);
  }
  if (fromRight) return `polygon(${width}px 0px, ${width}px ${height}px, ${points.reverse().join(', ')})`;
  return `polygon(0px 0px, ${points.join(', ')}, 0px ${height}px)`;
}

function Pill({ children, tone = 'neutral' }: { children: ReactNode; tone?: 'neutral' | 'lime' | 'peach' | 'green' | 'blue' }) {
  return <span className={`pill pill-${tone}`}>{children}</span>;
}
function Progress({ value, color = 'blue' }: { value: number; color?: 'blue' | 'lime' | 'orange' }) {
  return <div className="progress"><div className={`progress-fill progress-${color}`} style={{ width: `${Math.max(0, Math.min(100, value))}%` }} /></div>;
}
function Empty({ title, message }: { title: string; message: string }) { return <div className="empty-state"><CircleHelp size={25} /><strong>{title}</strong><span>{message}</span></div>; }

function categorySuggestion(transaction: Transaction): string {
  // Do not infer personal merchant rules from hardcoded demo-name examples.
  return transaction.category && transaction.category !== 'Uncategorized'
    ? transaction.category : 'Uncategorized';
}

function CategorySelector({ transaction, disabled, onSelect }: {
  transaction: Transaction; disabled: boolean; onSelect: (category: string) => void;
}) {
  const pending = Boolean(transaction.needs_review);
  const suggestion = categorySuggestion(transaction);
  return <select
    className={'category-choice ' + (pending ? 'category-pending' : 'category-confirmed')}
    aria-label={'Category for ' + transaction.merchant + (pending ? ', suggested but unverified' : '')}
    value={pending ? '' : transaction.category}
    disabled={disabled}
    onChange={event => { if (event.target.value) onSelect(event.target.value); }}
  >
    {pending && <option value="" disabled>{suggestion === 'Uncategorized' ? 'Uncategorized' : suggestion + '?'}</option>}
    {!pending && !categoryOptions.includes(transaction.category) && <option value={transaction.category}>{transaction.category}</option>}
    {categoryOptions.map(item => <option value={item} key={item}>{item}</option>)}
  </select>;
}


export default function App() {
  const {language,setLanguage,t,tx:translatePair}=useLanguage();
  const localizedMonthLabel=new Intl.DateTimeFormat(
    language==='id'?'id-ID':'en-US',{month:'short',year:'numeric'}
  ).format(new Date()).toUpperCase();
  const [theme, setTheme] = useState<Theme>(() => localStorage.getItem('pennyglide.theme') === 'dark' ? 'dark' : 'light');
  const transitioningTheme = useRef(false);
  const [page, setPage] = useState<Page>('Dashboard');
  const [investmentModule,setInvestmentModule]=useState<InvestmentModulePreference|null>(null);
  const [investmentModuleSaving,setInvestmentModuleSaving]=useState(false);
  const investmentsEnabled=investmentModule?.enabled===true;
  const [brokerCatalog,setBrokerCatalog] = useState<InvestmentBrokerCatalogue | null>(null);
  const [investmentAccount,setInvestmentAccount] = useState<InvestmentBrokerAccount | null>(null);
  const [brokerChoice,setBrokerChoice] = useState('XC');
  const [brokerLoading,setBrokerLoading] = useState(false);
  const [brokerSaving,setBrokerSaving] = useState(false);
  const [brokerError,setBrokerError] = useState('');
  const [brokerNotice,setBrokerNotice] = useState('');

  const [data, setData] = useState<Dashboard | null>(null);
  const [tx, setTx] = useState<Transaction[]>([]);
  const [report, setReport] = useState<Report | null>(null);
  const [sim, setSim] = useState<Simulation | null>(null);
  const [price, setPrice] = useState('2400000');
  const [saved, setSaved] = useState('0');
  const [targetMonths, setTargetMonths] = useState('6');
  const [plannedMonthly, setPlannedMonthly] = useState('');
  const [drawer, setDrawer] = useState<Drawer>('none');
  const [review, setReview] = useState<Transaction | null>(null);
  const [category, setCategory] = useState('Food & drinks');
  const [remember, setRemember] = useState(true);
  const [allocateTo, setAllocateTo] = useState<Goal | null>(null);
  const [allocAmount, setAllocAmount] = useState('100000');
  const [incomeOpen, setIncomeOpen] = useState(false);
  const [incomeDate, setIncomeDate] = useState(todayLocal);
  const [incomeSource, setIncomeSource] = useState('');
  const [incomeAmount, setIncomeAmount] = useState('');
  const [incomeNote, setIncomeNote] = useState('');
  const [createGoal, setCreateGoal] = useState(false);
  const [goalName, setGoalName] = useState('');
  const [goalTarget, setGoalTarget] = useState('');
  const [reconcile, setReconcile] = useState(false);
  const [bankBalance, setBankBalance] = useState('');
  const [balanceMode, setBalanceMode] = useState<'opening' | 'current'>('current');
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [gmailStatus, setGmailStatus] = useState<GmailStatus | null>(null);
  const [gmailCandidates, setGmailCandidates] = useState<GmailCandidate[]>([]);
  const [gmailScanSummary, setGmailScanSummary] = useState<GmailSyncSummary | null>(null);
  const [gmailChoices, setGmailChoices] = useState<Record<number, string>>({});
  const [gmailRemember, setGmailRemember] = useState<Record<number, boolean>>({});
  const [gmailBusy, setGmailBusy] = useState(false);
  const [categorySavingId, setCategorySavingId] = useState<number | null>(null);
  const [menuOpen, setMenuOpen] = useState(false);

  const reload = useCallback(async () => {
    try {
      const [dashboard, transactions, reports, candidates, modules] =
        await Promise.all([api.dashboard(), api.transactions(), api.reports(),
          api.gmailCandidates(), api.investmentModule()]);
      setData(dashboard); setTx(transactions); setReport(reports);
      setGmailCandidates(candidates); setInvestmentModule(modules); setError('');
    } catch (e) { setError((e as Error).message); }
    finally { setLoading(false); }
  }, []);
  useEffect(() => { void reload(); }, [reload]);
  const refreshGmail = useCallback(async () => {
    const [status, candidates] = await Promise.all([api.gmailStatus(), api.gmailCandidates()]);
    setGmailStatus(status); setGmailCandidates(candidates);
  }, []);
  // Keep review counts synchronized while background Gmail polling runs.
  // Only read local API state; never poll Gmail directly from the browser.
  useEffect(() => {
    const interval = window.setInterval(() => {
      if (document.visibilityState !== 'visible') return;
      void Promise.all([api.dashboard(), api.gmailCandidates()])
        .then(([dashboard, candidates]) => {
          setData(dashboard);
          setGmailCandidates(candidates);
        }).catch(() => {});
    }, 60_000);
    return () => window.clearInterval(interval);
  }, []);
  useEffect(() => {
    if (drawer !== 'sync') return;
    void refreshGmail().catch(e => setError((e as Error).message));
  }, [drawer, refreshGmail]);
  useEffect(() => {
    if (new URLSearchParams(window.location.search).get('gmail') !== 'connected') return;
    history.replaceState(null, '', window.location.pathname);
    void Promise.all([refreshGmail(), reload()]).catch(e => setError((e as Error).message));
  }, [reload, refreshGmail]);
  useEffect(() => { document.documentElement.dataset.theme = theme; localStorage.setItem('pennyglide.theme', theme); }, [theme]);
  useEffect(() => {
    if (page !== 'Simulator') return;
    const p = Math.max(1, Math.round(Number(price) || 1));
    const s = Math.max(0, Math.round(Number(saved) || 0));
    const months = Math.max(1, Math.min(120, Math.round(Number(targetMonths) || 6)));
    const manual = plannedMonthly.trim();
    const manualValue = manual === '' ? undefined : Number(manual);
    let active = true;
    setSim(null); // A new input must not display a previous simulation as current.
    if (manualValue !== undefined &&
      (!Number.isSafeInteger(manualValue) || manualValue <= 0 || manualValue > 1_000_000_000_000)) {
      return () => { active = false; };
    }
    void api.simulator(p, s, undefined, months, manualValue)
      .then(result => { if (active) setSim(result); })
      .catch(e => { if (active) setError((e as Error).message); });
    return () => { active = false; };
  }, [page, price, saved, targetMonths, plannedMonthly, data]);

  function openIncomeForm(){
    setIncomeDate(todayLocal());
    setIncomeSource('');
    setIncomeAmount('');
    setIncomeNote('');
    setIncomeOpen(true);
  }
  useEffect(()=>{
    if(page!=='Investments'||!investmentsEnabled) return;
    let cancelled=false;
    setBrokerLoading(true);
    setBrokerError('');
    Promise.all([api.investmentBrokers(),api.investmentAccount()]).then(([catalog,account])=>{
      if(cancelled)return;
      setBrokerCatalog(catalog);
      setInvestmentAccount(account);
      setBrokerChoice(account.broker_code);
    }).catch((e:Error)=>{if(!cancelled)setBrokerError(e.message)})
      .finally(()=>{if(!cancelled)setBrokerLoading(false)});
    return ()=>{cancelled=true};
  },[page,investmentsEnabled]);
  async function saveBrokerChoice(){
    if(brokerSaving || !investmentAccount?.editable) return;
    setBrokerSaving(true);
    setBrokerError('');
    setBrokerNotice('');
    try{
      const account=await api.selectInvestmentBroker(brokerChoice);
      setInvestmentAccount(account);
      setBrokerNotice('Brokerage preference saved on this device.');
    }catch(e){setBrokerError((e as Error).message)}
    finally{setBrokerSaving(false)}
  }
  async function updateInvestmentModule(enabled:boolean){
    if(!investmentModule || investmentModuleSaving) return;
    setInvestmentModuleSaving(true);
    setError('');setNotice('');
    try {
      const saved=await api.setInvestmentModule(enabled);
      setInvestmentModule(saved);
      if(!saved.enabled && page==='Investments'){setPage('Dashboard')}
      setNotice(saved.enabled ?
        'Investments enabled. Choose your brokerage to begin tracking.' :
        'Investments disabled. Existing portfolio records are preserved.');
    }catch(e){setError((e as Error).message)}
    finally{setInvestmentModuleSaving(false)}
  }
  function changePage(next: Page) {
    if(next==='Investments' && !investmentsEnabled){
      setDrawer('modules');setMenuOpen(false);return;
    }
    setPage(next);setDrawer('none');setMenuOpen(false);
    window.scrollTo({ top: 0, behavior: 'smooth' });
  }
  async function toggleTheme() {
    if (transitioningTheme.current) return;
    const next: Theme = theme === 'light' ? 'dark' : 'light';
    const reduced = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    const doc = document as TransitionDocument;
    if (reduced || !doc.startViewTransition) { setTheme(next); return; }

    transitioningTheme.current = true;
    try {
      // Build the wave before capturing the new view to avoid work after the snapshot.
      const frames = Array.from({ length: 11 }, (_, index) => {
        const progress = index / 10;
        return { clipPath: wavePolygon(progress, next === 'dark'), offset: progress };
      });
      const vt = doc.startViewTransition(() => {
        flushSync(() => { setTheme(next); document.documentElement.dataset.theme = next; });
      });
      await vt.ready;
      const animation = document.documentElement.animate(frames, {
        duration: 800,
        easing: 'ease-in-out',
        pseudoElement: '::view-transition-new(root)',
      });
      await animation.finished.catch(() => undefined);
    } catch { setTheme(next); }
    finally { transitioningTheme.current = false; }
  }
  function openReview(item: Transaction) {
    setReview(item); setCategory(item.needs_review ? '' : item.category);
    setRemember(false); setError('');
  }
  async function perform(op: () => Promise<unknown>, message: string, close: () => void) {
    setBusy(true); setError('');
    try { await op(); await reload(); close(); setNotice(message); window.setTimeout(() => setNotice(''), 4200); }
    catch (e) { setError((e as Error).message); }
    finally { setBusy(false); }
  }
  function openBalanceDialog() {
    setBalanceMode('current');
    // Require an actual entry rather than silently accepting the model estimate.
    setBankBalance('');
    setReconcile(true);
  }
  const totals = data?.totals ?? { income: 0, expense: 0 };
  const monthlyTotals = data?.month_to_date ?? totals;
  const monthPeriod = data?.score_details?.period ?? todayLocal().slice(0, 7);
  const estimatedPurchaseRemaining = Math.max(0, Math.round(Number(price) || 0) - Math.round(Number(saved) || 0));
  const requestedHorizon = Math.max(1, Math.min(120, Math.round(Number(targetMonths) || 6)));
  const requiredMonthly = sim?.required_monthly ?? Math.ceil(estimatedPurchaseRemaining / requestedHorizon);
  const manualPlanValue = Number(plannedMonthly);
  const manualPlanInvalid = plannedMonthly.trim() !== '' &&
    (!Number.isSafeInteger(manualPlanValue) || manualPlanValue <= 0 || manualPlanValue > 1_000_000_000_000);
  const available = data?.balance.available ?? 0;
  const reviewed = useMemo(() => tx.filter(t => t.needs_review), [tx]);
  const pendingTotal = Math.max(data?.review_count ?? 0, reviewed.length + gmailCandidates.length);
  const gmailPendingIncome = data?.review_breakdown?.gmail_income_pending ??
    gmailCandidates.filter(c => c.kind === 'income').length;
  const spendCategories = useMemo(() => {
    const sums: Record<string, number> = {};
    tx.filter(item => item.kind === 'expense' && item.date.startsWith(monthPeriod + '-')
      && !['transfer', 'investment', 'investments'].includes(item.category.toLowerCase())).forEach(item => {
      sums[item.category] = (sums[item.category] ?? 0) + item.amount;
    });
    return Object.entries(sums).sort((a, b) => b[1] - a[1]);
  }, [tx, monthPeriod]);
  const reportCategories = Object.entries(report?.categories ?? {}).sort((a, b) => b[1] - a[1]);
  const maxReportCategory = Math.max(1, ...reportCategories.map(c => c[1]));
  const maxCategory = Math.max(1, ...spendCategories.map(c => c[1]));
  const paymentMethods = useMemo(() => {
    const sums: Record<string, { amount: number; count: number }> = {};
    tx.filter(item => item.kind === 'expense').forEach(item => {
      const row = sums[item.method] ?? { amount: 0, count: 0 };
      row.amount += item.amount; row.count += 1; sums[item.method] = row;
    });
    return Object.entries(sums).sort((a, b) => b[1].amount - a[1].amount);
  }, [tx]);
  const trendMonths = report?.months.slice(-6) ?? [];
  const maxTrend = Math.max(1, ...trendMonths.flatMap(m => [m.income, m.expense]));
  const gmailConnected = Boolean(data && data.sync.enabled && data.sync.mode !== 'demo');
  const personalMode = data?.data_mode === 'personal';

  async function saveCategoryInline(transaction: Transaction, selectedCategory: string) {
    if (categorySavingId !== null) return;
    setCategorySavingId(transaction.id); setError('');
    try {
      // Inline changes confirm this one transaction; saving a merchant-wide rule requires the review dialog.
      await api.correctCategory(transaction.id, selectedCategory, false);
      await reload();
      setNotice('Category saved for ' + transaction.merchant + '.');
      window.setTimeout(() => setNotice(''), 4200);
    } catch (err) {
      setError((err as Error).message);
    } finally { setCategorySavingId(null); }
  }


  async function gmailConnect() {
    if (gmailBusy) return;
    setGmailBusy(true); setError('');
    try {
      const response = await api.gmailConnect();
      window.location.assign(response.authorization_url);
    } catch (e) {setError((e as Error).message);setGmailBusy(false);}
  }
  async function gmailSync(reprocessWindow: 0 | 7 | 30 = 0) {
    if (gmailBusy) return;
    setGmailBusy(true);setError('');
    try {
      const result = reprocessWindow === 30 ? await api.gmailReprocessMonth() :
        reprocessWindow === 7 ? await api.gmailReprocessWeek() : await api.gmailSync();
      setGmailScanSummary(result);
      await Promise.all([refreshGmail(),reload()]);
      setNotice('Gmail: ' + result.scanned + ' scanned, ' + (result.reprocessed ?? 0) +
        ' reprocessed, ' + result.pending_added + ' new candidates (' +
        (result.income_candidates_added ?? 0) + ' incoming, ' +
        (result.expense_candidates_added ?? 0) + ' outgoing), ' +
        result.skipped + ' skipped, ' + result.duplicates + ' duplicates' +
        (result.truncated ? ' (scan limit reached)' : '') + '.');
      window.setTimeout(()=>setNotice(''),9000);
    } catch(e){setError((e as Error).message);}
    finally {setGmailBusy(false);}
  }
  async function gmailDecision(id: number, action: 'approve' | 'reject') {
    if (gmailBusy) return;
    setGmailBusy(true);setError('');
    try {
      if (action==='approve') {
        const candidate=gmailCandidates.find(item=>item.id===id);
        const category=gmailChoices[id] || (candidate?.suggested_category &&
          categoryOptions.includes(candidate.suggested_category) ? candidate.suggested_category :
          candidate?.category && candidate.category !== 'Uncategorized' &&
          categoryOptions.includes(candidate.category) ? candidate.category :
          candidate?.kind==='income' ? 'Income' : '');
        if (!category){setError('Choose a category before confirming the transaction.');return;}
        await api.gmailApprove(id,category,Boolean(gmailRemember[id] && candidate?.can_remember_merchant &&
          candidate?.kind === 'expense'));
      } else {await api.gmailReject(id);}
      await Promise.all([refreshGmail(),reload()]);
      setNotice(action==='approve' ? 'Confirmed Gmail transaction added to local records.' : 'Candidate ignored.');
      window.setTimeout(()=>setNotice(''),4300);
    }catch(e){setError((e as Error).message);}
    finally{setGmailBusy(false);}
  }
  async function gmailDisconnect() {
    if (gmailBusy || !window.confirm('Remove local Gmail authorization? Confirmed transactions stay in Pennyglide. You can also revoke access from your Google Account.'))return;
    setGmailBusy(true);setError('');
    try {
      await api.gmailDisconnect();
      await Promise.all([refreshGmail(),reload()]);
      setNotice('Local Gmail authorization removed.');
    }catch(e){setError((e as Error).message);}
    finally{setGmailBusy(false);}
  }

  function candidateCategory(candidate: GmailCandidate): string {
    if (gmailChoices[candidate.id]) return gmailChoices[candidate.id];
    const suggestion = candidate.suggested_category ?? candidate.category;
    if (suggestion && suggestion !== 'Uncategorized' && categoryOptions.includes(suggestion)) return suggestion;
    return candidate.kind === 'income' ? 'Income' : '';
  }

  function renderGmailCandidate(candidate: GmailCandidate) {
    const chosen = candidateCategory(candidate);
    const reason = candidate.suggestion_source === 'remembered_rule'
      ? 'Suggested from a category rule you previously saved for this merchant.'
      : candidate.suggestion_source === 'confirmed_history'
      ? 'Suggested from 2+ consistently categorized transactions with this exact merchant and payment method.'
      : candidate.suggestion_source === 'parser_rule'
      ? 'Suggested from notification details; not yet verified.'
      : candidate.suggestion_source === 'income_kind'
      ? 'Incoming funds detected; confirm the direction and source before recording.'
      : !candidate.can_remember_merchant && candidate.kind === 'expense'
      ? 'Generic payment-channel label; cannot safely learn this merchant.'
      : 'No reliable category history yet. Select a category before confirming.';
    return <div className="gmail-candidate" key={candidate.id}>
      <div className="gmail-candidate-summary">
        <strong>{candidate.merchant}</strong>
        <span>{candidate.date} · {candidate.method} · {candidate.kind} · Gmail candidate (not recorded)</span>
        <b>{candidate.kind === 'expense' ? '−' : '+'}{currency(candidate.amount)}</b>
      </div>
      <p className="candidate-provenance">{reason}</p>
      <label>Category
        <select value={chosen}
          onChange={e => setGmailChoices(prev => ({...prev, [candidate.id]:e.target.value}))}
          disabled={gmailBusy}>
          <option value="" disabled>{t("Select a category")}</option>
          {categoryOptions.filter(option => candidate.kind === 'income' ? option === 'Income' :
            option !== 'Income').map(option =>
            <option value={option} key={option}>{option}</option>)}
        </select>
      </label>
      {candidate.kind === 'expense' && candidate.can_remember_merchant &&
        <label className="gmail-remember-row">
          <input type="checkbox" checked={Boolean(gmailRemember[candidate.id])}
            onChange={e => setGmailRemember(prev => ({...prev,[candidate.id]:e.target.checked}))}
            disabled={gmailBusy}/>
          Remember this category for this exact merchant
        </label>}
      <div className="gmail-actions">
        <button className="primary" disabled={gmailBusy || !chosen}
          onClick={() => void gmailDecision(candidate.id,'approve')}>Confirm &amp; add</button>
        <button className="secondary" disabled={gmailBusy}
          onClick={() => void gmailDecision(candidate.id,'reject')}>{t("Ignore")}</button>
      </div>
    </div>;
  }

  const visibleNav=nav.filter(item=>item.page!=='Investments'||investmentsEnabled);
  const visibleMobilePages=mobilePages.filter(p=>p!=='Investments'||investmentsEnabled);
  const themeButton = <button className="icon-button theme-control" onClick={() => void toggleTheme()} aria-label={`Switch to ${theme === 'light' ? 'dark' : 'light'} mode`} title="Change theme with wave transition">{theme === 'light' ? <Moon size={19} /> : <Sun size={19} />}</button>;
  return <div className="app">
    <aside className="sidebar">
      <div className="brand"><span className="brand-logo"><img src={asset("brand-mark")} alt="" width="42" height="42" /></span><span>pennyglide</span></div>
      <div className="side-label">{t('YOUR WORKSPACE')}</div>
      <nav aria-label="Desktop navigation">{visibleNav.map(({ page: n }) => <button key={n} className={`side-link ${page === n ? 'active' : ''}`} onClick={() => changePage(n)}>{n==='Investments' ? <TrendingUp className="side-pictogram" size={25} aria-hidden="true"/> :
          <img className="side-pictogram" src={asset(desktopIcons[n])} alt="" width="25" height="25" />}<span>{t(n === 'Simulator' ? 'Purchase simulator' : n === 'Goals' ? 'Savings goals' : n)}</span></button>)}</nav>
      <div className="sidebar-footer">
        <button type="button" className="workspace-modules-trigger"
          onClick={()=>setDrawer('modules')}>
          <SlidersHorizontal size={16}/> {t('Workspace modules')}
        </button>
        <div className="sidebar-rule" /><strong>{t('LOCAL FIRST')}</strong>
        <span>{t('Data stored on your device')}</span>
        <Pill tone="lime">{t(personalMode ? "PERSONAL MODE" : "DEMO MODE")}</Pill>
      </div>
    </aside>
    <div className="app-main">
      <header className={'top-bar ' + (page === 'Transactions' ? 'activity-header' : '')}>
        <div className="headlines"><div className="eyebrow-mobile">{localizedMonthLabel} · {personalMode ? "PERSONAL" : "DEMO"}</div><h1>{page === 'Dashboard' ? <><span className="desktop-only-title">{t("Overview")}</span><span className="mobile-only-title">{t("Your money.")}</span></> : page === 'Transactions' ? <><span className="desktop-only-title">{t("Transactions")}</span><span className="mobile-only-title">{t("Activity")}</span></> : t(page === 'Goals' ? 'Savings goals' : page === 'Simulator' ? 'Before you buy' : page)}</h1><p>{t(page === 'Dashboard' ? 'Your money, prioritized.' : page === 'Transactions' ? (gmailConnected ? 'Review imported transactions · check every suggestion' : 'Review demo transactions · Gmail import not connected') : page === 'Investments' ? 'Your brokerage account and future holdings.' : page === 'Simulator' ? 'A better buying decision starts with a plan.' : page === 'Goals' ? 'Make room for the things that matter.' : 'Financial clarity, without a spreadsheet.')}</p></div>
        <div className="header-actions">
          <label className="language-switch" htmlFor="pennyglide-language" title={translatePair('Bahasa tampilan','Display language')}>
            <span>{translatePair('Bahasa','Language')}</span>
            <select id="pennyglide-language" value={language}
              aria-label={translatePair('Bahasa tampilan','Display language')}
              onChange={e=>setLanguage(e.target.value==='en'?'en':'id')}>
              <option value="id">ID</option><option value="en">EN</option>
            </select>
          </label>
          {themeButton}<Pill tone="blue">{localizedMonthLabel} · {personalMode ? "PERSONAL" : "DEMO"}</Pill><button className="header-sync" onClick={() => setDrawer('sync')}><RefreshCw size={15} /> <span>{t("Data status")}</span></button><div className="mobile-menu"><button className="icon-button" onClick={() => setMenuOpen(!menuOpen)} aria-label="More pages"><Menu size={21} /></button>{menuOpen && <div className="mobile-pop"><button onClick={() => changePage('Reports')}>{t("Reports")}</button><button onClick={()=>{setMenuOpen(false);setDrawer('modules')}}>{t("Workspace modules")}</button><button onClick={openBalanceDialog}>{t("Reconcile balance")}</button></div>}</div></div>
      </header>
      {error && <div role="alert" className="error-banner"><strong>{t("Action needed:")}</strong> {error}<button onClick={() => setError('')} aria-label="Dismiss error"><X size={18}/></button></div>}
      {notice && <div role="status" className="notice"><Check size={16} />{notice}</div>}
      {loading ? <div className="loading-view"><RefreshCw className="spin" /> {t("Loading local finance data…")}</div> : !data ? <div className="connection-view"><Empty title="Local backend unavailable" message="Start the Rust API on port 9998, then refresh this page." /><button className="primary" onClick={() => void reload()}>{t("Retry connection")}</button></div> : <main className="page-area" key={page}>
        {page === 'Dashboard' && personalMode && <div className="income-action-strip">
          <span>{t("Income not notified by Gmail? Add it to your personal ledger.")}</span>
          <button className="primary" onClick={openIncomeForm}><Plus size={16}/> {t("Add income")}</button>
        </div>}
        {page === 'Dashboard' && <>
          <div className="overview-kpis">
            <button className="card hero-card texture-contour reveal" style={{ '--order': 0 } as CSSProperties} onClick={() => setDrawer('balance')}>
              <div className="hero-summary">
                <div className="hero-main">
                  <div className="kicker">{t("AVAILABLE TO SPEND")}</div>
                  <div className="hero-number">{currency(available)}</div>
                  <p>{personalMode ? (data.balance.balance_mode === 'opening' ?
                    'Opening balance + recorded cash flow − goal reserves' :
                    'Latest balance check + newer cash flow − goal reserves') :
                    'Recorded balance − virtual allocations'}</p>
                  <span className="hero-status">● &nbsp;{personalMode ? 'Estimated from recorded transactions · not a live bank balance' : 'Demo only · no bank link'}</span>
                </div>
                <div className="hero-breakdown" aria-label="Recorded balance and allocations">
                  <span>{t("LAST RECORDED")}</span><strong>{currency(data.balance.bank_balance)}</strong>
                  <span>{t("GOALS RESERVED")}</span><strong>{currency(data.balance.reserved)}</strong>
                </div>
              </div>
            </button>
            <button className="card reserved-card texture-stack reveal" style={{ '--order': 1 } as CSSProperties} onClick={() => setDrawer('reserved')}>
              <div className="kicker">{t("RESERVED FOR GOALS")}</div>
              <div className="kpi-number">{currency(data.balance.reserved)}</div>
              <p>Virtual reservations · {personalMode ? 'personal' : 'demo'}</p>
              <Progress value={data.balance.estimated_balance > 0 ? data.balance.reserved / data.balance.estimated_balance * 100 : 0}/>
            </button>
            <button className="card score-card texture-rings reveal" style={{ '--order': 2 } as CSSProperties} onClick={() => setDrawer('score')}>
              <div className="kicker">{t("FINANCIAL WELLNESS")}</div>
              <div className="score-line"><strong>{data.score ?? '—'}</strong><small>/100</small></div>
              <Pill tone={data.score === null || data.score < 70 ? 'peach' : 'green'}>{data.score === null ? 'Insufficient data' : data.score >= 70 ? 'On track' : 'Review cash flow'}</Pill><p>Recorded {monthPeriod} · internal estimate</p>
            </button>
            <button className="card sync-card reveal" style={{ '--order': 3 } as CSSProperties} onClick={() => setDrawer('sync')}>
              <div className="kicker">{t("EMAIL IMPORT")}</div><h3>{gmailConnected ? 'Gmail import enabled' : 'Gmail not linked'}</h3>
              <Pill tone="blue">{gmailConnected ? 'Check import status' : '● No emails accessed'}</Pill>
              <p>{gmailConnected ? 'Verify imported records' : 'No Gmail records imported yet'}</p>
            </button>
          </div>
          <div className="mobile-finance-pulse card reveal" style={{ '--order': 1 } as CSSProperties}>
            <div className="mobile-score-pulse"><span>{t("Financial wellness")}</span><strong>{data.score ?? '—'}<small> /100 · estimate</small></strong></div>
            <div className="mobile-review-pulse"><span>{t("Review queue")}</span><strong>{pendingTotal} to review</strong><button className="pill pill-blue" onClick={() => changePage('Transactions')}>{t("Review items")}</button></div>
          </div>
          <div className="mobile-monthly card reveal" style={{ '--order': 2 } as CSSProperties}>
            <h2>{t("This month")}</h2><div className="mobile-monthly-totals"><span>Income {currency(monthlyTotals.income)}</span><span>Spent {currency(monthlyTotals.expense)}</span></div>
            <Progress value={monthlyTotals.income > 0 ? monthlyTotals.expense / monthlyTotals.income * 100 : 0} />
            <small>{monthlyTotals.income > 0 ? Math.round(monthlyTotals.expense / monthlyTotals.income * 100) + '%' : 'No income'} · current month to date</small>
          </div>
          <div className="overview-mid">
            <section className="card reviews-card texture-grain reveal" style={{ '--order': 4 } as CSSProperties}>
              <div className="card-top review-heading">
                <div><h2>{pendingTotal} items need review</h2><p>{t("Gmail candidates are not recorded until you confirm; category reviews are separate.")}</p></div>
                <button className="review-now" onClick={() => changePage('Transactions')}>{t("Review now")} <ArrowRight size={15}/></button>
              </div>
              <div className="transaction-preview">
                {reviewed.slice(0, 3).map(t => <div key={t.id} className="preview-row">
                  <button className="preview-merchant" onClick={() => openReview(t)} aria-label={'Review transaction by ' + t.merchant}>
                    <span className="avatar">{t.merchant.charAt(0)}</span>
                    <span className="preview-meta"><strong>{t.merchant}</strong><small>{t.method} · {t.date} · {personalMode ? 'personal' : 'demo'}</small></span>
                  </button>
                  <b>−{currency(t.amount)}</b>
                  <CategorySelector transaction={t} disabled={categorySavingId !== null} onSelect={selected => void saveCategoryInline(t, selected)} />
                </div>)}
                {reviewed.length < 3 && gmailCandidates.slice(0,3-reviewed.length).map(candidate =>
                  <div key={'gmail-'+candidate.id} className="preview-row">
                    <button className="preview-merchant" onClick={() => changePage('Transactions')}
                      aria-label={'Review unrecorded Gmail candidate ' + candidate.merchant}>
                      <span className="avatar">{candidate.merchant.charAt(0)}</span>
                      <span className="preview-meta"><strong>{candidate.merchant}</strong>
                        <small>Gmail candidate · not recorded · {candidate.date}</small></span>
                    </button>
                    <b>{candidate.kind==='income' ? '+' : '−'}{currency(candidate.amount)}</b>
                  </div>)}
                {pendingTotal === 0 && <div className="inline-empty">{t("No Gmail candidates or recorded transactions awaiting review.")}</div>}
              </div>
            </section>
            <button className="card category-card texture-rings reveal" style={{ '--order': 5 } as CSSProperties} onClick={() => setDrawer('categories')}>
              <div className="card-top"><div><h2>{t("Where it went")}</h2><p>{t("This month's spending")}</p></div></div>
              <div className="category-list">{spendCategories.slice(0, 4).map(([name, amount]) => <div className="category-row" key={name}><div><span>{name}</span><span>{compact(amount)}</span></div><Progress value={amount / maxCategory * 100}/></div>)}</div>
            </button>
            <section className="card goal-snapshot texture-contour reveal" style={{ '--order': 6 } as CSSProperties}>
              <div className="kicker">{t("SAVINGS GOAL")}</div>
              {data.goals[0] ? <><h2>{data.goals[0].name}</h2><p>{currency(data.goals[0].funded)} / {currency(data.goals[0].target)}</p><Progress color="lime" value={data.goals[0].progress}/><small>{data.goals[0].progress}% funded</small><button className="inline-primary" onClick={() => changePage('Goals')}>{t("+ Add allocation")}</button></> : <Empty title="No goals" message="Create your first goal."/>}
            </section>
          </div>
          <button className="mobile-recent-demo card texture-grain reveal" style={{ '--order': 5 } as CSSProperties} onClick={() => changePage('Transactions')}>
            <span><strong>{personalMode ? 'Recent activity' : 'Recent demo activity'}</strong><small>{tx[0] ? tx[0].merchant + ' · ' + tx[0].method + ' · ' + currency(tx[0].amount) : 'No transactions recorded'}</small></span>
            <Pill tone="peach">{personalMode ? "PERSONAL" : "DEMO"}</Pill>
          </button>
          <div className="overview-bottom">
            <button className="card chart-card texture-grid reveal" style={{ '--order': 7 } as CSSProperties} onClick={() => setDrawer('cashflow')}>
              <div className="card-top"><div><h2>{t("Cash flow")}</h2><p>{t("Monthly income vs spending")}</p></div><Pill>{t("Last 6 months")}</Pill></div>
              <div className="cashflow-series" aria-label="Income and spending by month">
                {trendMonths.map(month => <div className="cashflow-month" key={month.month} title={month.month + ': income ' + currency(month.income) + ', expenses ' + currency(month.expense)}>
                  <div className="cashflow-bars"><span className="cashflow-income" style={{ height: Math.max(7, month.income / maxTrend * 100) + '%' }}/><span className="cashflow-expense" style={{ height: Math.max(7, month.expense / maxTrend * 100) + '%' }}/></div>
                  <small>{monthLabel(month.month)}</small>
                </div>)}
                {trendMonths.length === 0 && <div className="inline-empty">{t("No monthly history yet")}</div>}
              </div>
              <div className="chart-labels"><span><i className="dot dot-blue"/> {t("Income")}</span><span><i className="dot dot-slate"/> {t("Expenses")}</span></div>
            </button>
            <section className="card simulator-preview texture-contour reveal" style={{ '--order': 8 } as CSSProperties}>
              <div className="card-top"><div><h2>{t("Before you buy")}</h2><p>{t("See what a purchase changes")}</p></div></div>
              <div className="sim-preview-body"><div className="sim-icon"><CreditCard size={27}/></div><div><strong>{t("New headphones")}</strong><small>Target {currency(2_400_000)}</small></div></div>
              <div className="divider"/><small>{t("Recorded surplus this month (not a forecast)")}</small><h2>{compact(Math.max(0, monthlyTotals.income - monthlyTotals.expense))}</h2>
              <button className="inline-primary" onClick={() => changePage('Simulator')}>{t("Try simulator")} <ArrowRight size={14}/></button>
            </section>
            <button className="card streak-preview texture-ticks reveal" style={{ '--order': 9 } as CSSProperties} onClick={() => setDrawer('streak')}>
              <div className="kicker">{t("YOUR STREAK")}</div><div className="streak-number">{data.streak_weeks} <span>{t("weeks")}</span></div><p>{t("Based on logged allocations")}</p>
              <div className="week-boxes">{'MTWTFSS'.split('').map((d, i) => <span key={i} className={i < Math.min(data.streak_weeks, 7) ? 'filled' : ''}>{d}</span>)}</div>
              <small>{t("Weekly saving progress")}</small>
            </button>
          </div>
        </>}
        {page === 'Transactions' && <>
          {personalMode && <div className="income-action-strip">
            <span>{t("Record an incoming payment manually. It will be included in your cash flow.")}</span>
            <button className="primary" onClick={openIncomeForm}><Plus size={16}/> {t("Add income")}</button>
          </div>}
          <div className="transaction-desktop-layout">
            <section className="card review-queue-panel texture-grain reveal" style={{ '--order': 0 } as CSSProperties}>
              <div className="card-top"><div><h2>{t("Needs review")}</h2><p>{t("Review unrecorded Gmail candidates and uncategorized transactions in one place.")}</p></div><Pill tone="peach">{pendingTotal} pending</Pill></div>
              <div className="queue-items">
                {gmailCandidates.length > 0 && <div className="queue-group">
                  <h3>{t("Gmail candidates")} <span>{gmailCandidates.length} unrecorded</span></h3>
                  <p className="gmail-help">Review the amount, direction and category. Only Confirm &amp; add creates a transaction.</p>
                  <div className="review-gmail-grid">{gmailCandidates.slice(0,8).map(renderGmailCandidate)}</div>
                  {gmailCandidates.length > 8 && <button className="secondary review-more" onClick={() => setDrawer('sync')}>
                    View all {gmailCandidates.length} Gmail candidates
                  </button>}
                </div>}
                {reviewed.length > 0 && <div className="queue-group">
                  <h3>{t("Recorded transactions")} <span>{reviewed.length} need category review</span></h3>
                  {reviewed.slice(0,5).map(t => <div className="queue-item" key={t.id}>
                    <button className="queue-merchant" onClick={() => openReview(t)}><strong>{t.merchant}</strong><small>{t.method} · Already recorded · Category unverified</small></button>
                    <CategorySelector transaction={t} disabled={categorySavingId !== null} onSelect={selected => void saveCategoryInline(t, selected)} />
                    <b>{t.kind==='income' ? '+' : '−'}{currency(t.amount)}</b>
                  </div>)}
                  {reviewed.length > 5 && <button className="review-more secondary" onClick={() => openReview(reviewed[0])}>{t("Review recorded items")}</button>}
                </div>}
                {pendingTotal === 0 && <div className="inline-empty">{t("No Gmail candidates or recorded transactions awaiting review.")}</div>}
              </div>
              {reviewed.length > 0 && <button className="review-now queue-cta" onClick={() => openReview(reviewed[0])}>{t("Review recorded categories")} <ArrowRight size={15}/></button>}
            </section>
            <div className="transaction-sidebar">
              <section className="card method-summary texture-rings reveal" style={{ '--order': 1 } as CSSProperties}>
                <h2>{personalMode ? 'Payment methods' : 'Demo payment methods'}</h2>
                {paymentMethods.slice(0, 3).map(([method, info]) => <div className="method-row" key={method}><div><strong>{method}</strong><small>{info.count} transactions recorded</small></div><strong>{currency(info.amount)}</strong></div>)}
                {paymentMethods.length === 0 && <div className="inline-empty">{t("No payment methods recorded.")}</div>}
              </section>
              <section className="card suggestion-explainer reveal" style={{ '--order': 2 } as CSSProperties}>
                <h2>{t("Category suggestions")}</h2>
                <p>{t("Saved rules and repeated, consistently confirmed transactions can suggest a category for an exact merchant and payment method.")}</p>
                <small>{t("No automatic approval. Generic QRIS channel labels are not learned as merchants.")}</small>
                <p className="gmail-help">Incoming Gmail candidates awaiting review: {gmailPendingIncome}. If an expected incoming transfer is missing, check the bank notification's sender and format; a scan cannot prove all deposits were found.</p>
              </section>
            </div>
          </div>
          <section className="card source-provenance texture-grain reveal" style={{ '--order': 3 } as CSSProperties}>
            <h2>Source &amp; reconciliation</h2>
            <p>{gmailConnected ? 'Gmail import is configured. Check imported records before relying on these totals.' : personalMode ? 'These are local records; your bank balance is never automatically synchronized.' : 'All transactions shown are demo. No Gmail messages or live bank balances were accessed.'}</p>
          </section>
          <div className="section-head desktop-transaction-heading"><div><h2>{t("All transactions")}</h2><p>{t("Recorded activity; categories can always be corrected.")}</p></div><Pill tone="blue">{tx.length} records</Pill></div>
          <section className="card full-card texture-grain desktop-transaction-table reveal">
            <div className="table-wrap"><table>
              <thead><tr><th>{t("Merchant / recipient")}</th><th>{t("Date")}</th><th>{t("Payment method")}</th><th>{t("Category")}</th><th className="right">{t("Amount")}</th><th></th></tr></thead>
              <tbody>{tx.map(t => <tr key={t.id}>
                <td><div className="merchant-cell"><span className="avatar">{t.merchant[0]}</span><span><strong>{t.merchant}</strong><small>{t.description}</small></span></div></td>
                <td>{t.date}</td><td><Pill>{t.method}</Pill></td>
                <td><CategorySelector transaction={t} disabled={categorySavingId !== null} onSelect={selected => void saveCategoryInline(t, selected)} /></td>
                <td className={'right amount ' + (t.kind === 'income' ? 'positive' : '')}>{t.kind === 'income' ? '+' : '−'}{currency(t.amount)}</td>
                <td><button className="text-button" onClick={() => openReview(t)}>{t("Edit")} <ChevronRight size={15}/></button></td>
              </tr>)}</tbody>
            </table></div>
          </section>
          <div className="transaction-mobile-list">
            <section className="card mobile-review-banner texture-ticks reveal">
              <h2>{pendingTotal} items to verify</h2><p>{gmailCandidates.length} unrecorded Gmail candidates · {reviewed.length} recorded category reviews</p>
              {pendingTotal > 0 && <button className="mobile-review-action" onClick={() => gmailCandidates.length > 0 ? setDrawer('sync') : openReview(reviewed[0])}>{t("Review items")} <ArrowRight size={14}/></button>}
            </section>
            {gmailCandidates.length > 0 && <section className="mobile-gmail-review">
              <div className="mobile-section-label">{t("GMAIL CANDIDATES — NOT RECORDED")}</div>
              {gmailCandidates.slice(0,4).map(renderGmailCandidate)}
              {gmailCandidates.length > 4 && <button className="secondary review-more" onClick={() => setDrawer('sync')}>Review all {gmailCandidates.length} candidates</button>}
            </section>}
            <div className="mobile-section-label">{t("RECENT TRANSACTIONS")}</div>
            {tx.map((t, i) => <div className="card mobile-transaction-card texture-contour reveal" key={t.id} style={{ '--order': Math.min(i, 5) } as CSSProperties}>
              <span className="avatar">{t.merchant.charAt(0)}</span>
              <div className="mobile-transaction-meta">
                <button onClick={() => openReview(t)}>{t.merchant}</button>
                <small>{t.method} · {t.date} · {personalMode ? 'personal' : 'demo'}</small>
                <CategorySelector transaction={t} disabled={categorySavingId !== null} onSelect={selected => void saveCategoryInline(t, selected)} />
              </div>
              <strong className={t.kind === 'income' ? 'positive' : ''}>{t.kind === 'income' ? '+' : '−'}{currency(t.amount)}</strong>
            </div>)}
            {tx.length === 0 && <Empty title="No transactions" message="Transactions will appear here when recorded." />}
          </div>
        </>}
        {page === 'Simulator' && <>
          <div className="simulator-layout"><section className="card simulator-form texture-contour reveal"><div className="kicker">{t("PLANNED PURCHASE")}</div><h2>{t("Should I buy it?")}</h2><label>{t("Purchase price (IDR)")}<input inputMode="numeric" type="number" min="1" value={price} onChange={e => setPrice(e.target.value)} /></label><label>{t("Already saved (IDR)")}<input inputMode="numeric" type="number" min="0" value={saved} onChange={e => setSaved(e.target.value)} /></label><label>{t("Target time (months)")}<input inputMode="numeric" type="number" min="1" max="120" value={targetMonths} onChange={e => setTargetMonths(e.target.value)} /></label>
              <label>{t("Planned saving per month (IDR, optional)")}<input inputMode="numeric" type="number" min="1" max="1000000000000" placeholder={'Auto: ' + currency(requiredMonthly)} value={plannedMonthly} aria-invalid={manualPlanInvalid} onChange={e => setPlannedMonthly(e.target.value)} /></label>
              {manualPlanInvalid && <p className="simulator-field-error" role="alert">{t("Enter a positive whole-rupiah monthly amount, or leave the field blank.")}</p>}
              <p className="muted">{t("Leave the planned amount blank to use the monthly contribution needed for your target. This is a hypothetical plan, not money you have available.")}</p></section><section className="card capacity-card texture-rings reveal" style={{ '--order': 1 } as CSSProperties}><div className="kicker">{t("ESTIMATED MONTHLY CAPACITY")}</div><div className="big-number">{sim ? currency(sim.monthly_capacity) : 'Calculating…'}</div><Pill tone={sim?.monthly_capacity ? 'green' : 'peach'}>{sim?.monthly_capacity ? 'History-based estimate' : 'No reliable surplus'}</Pill><p>{sim?.capacity_explanation ?? 'Checking completed months and current-month cash flow…'}</p></section></div>
          <div className="simulator-layout">
            <section className="card capacity-card texture-contour reveal"><div className="kicker">{t("REMAINING TO FUND")}</div><div className="big-number">{currency(sim?.needed ?? estimatedPurchaseRemaining)}</div><p>{t("Price minus money already saved.")}</p></section>
            <section className="card capacity-card texture-grid reveal"><div className="kicker">REQUIRED PER MONTH · {requestedHorizon} MONTHS</div><div className="big-number">{currency(requiredMonthly)}</div>
              <p>{estimatedPurchaseRemaining === 0 ? 'Target already funded.' :
                sim?.monthly_capacity && sim.monthly_capacity >= requiredMonthly ?
                'Recorded capacity may support the target, but is not guaranteed.' :
                'Estimated capacity falls short by ' + currency(sim?.monthly_shortfall ?? requiredMonthly) + ' per month.'}</p>
              {sim && sim.needed > 0 && <p className="simulator-plan-summary">Plan: {currency(sim.planned_monthly ?? requiredMonthly)}/month
                {sim.planned_months != null ? ' · Estimated ' + sim.planned_months + ' months' : ' · No completion timeline'}</p>}
            </section>
          </div>
          {sim && sim.needed > 0 && !sim.plan_supported && <div className="simulator-plan-alert" role="status">
            <strong>{t("Planning target is not covered by recorded cash flow")}</strong>
            <p>The selected plan assumes {currency(sim.planned_monthly ?? requiredMonthly)} per month.
              Estimated capacity is {currency(sim.monthly_capacity)}; the difference is {currency(sim.plan_monthly_gap ?? requiredMonthly)} per month.
              This is a hypothetical contribution, not an available balance or a financial guarantee.</p>
          </div>}
          <div className="section-head"><h2>{t("Explore saving plans")}</h2><p>{t("Hypothetical monthly contributions · not affordability forecasts")}</p></div>
          <div className="scenario-grid">
            {sim?.scenarios.map((scenario: Scenario, i: number) => {
              const selected = scenario.label === 'Meet target' || scenario.label === 'Your plan';
              return <div key={scenario.label} className={`card scenario-card texture-${selected ? 'stack' : 'none'} reveal ${selected ? 'selected' : ''}`} style={{ '--order': i + 2 } as CSSProperties}>
                <div className="kicker">{scenario.label}</div>
                <strong>{scenario.months === null ? 'No timeline' : scenario.months === 0 ? 'Already funded' : `${scenario.months} months`}</strong>
                <span>{currency(scenario.monthly)} / month</span>
                {selected && <Pill tone="lime">{scenario.label === 'Your plan' ? 'Your assumption' : 'Target-based plan'}</Pill>}
              </div>;
            })}
          </div>
          {sim && sim.scenarios.length === 0 && <p className="footnote">{t("This purchase is already fully funded by the saved amount entered above.")}</p>}
          <p className="footnote">{sim?.disclaimer ?? 'Illustrative scenarios are not a guarantee of affordability.'}</p><button className="primary" onClick={() => { changePage('Goals'); setCreateGoal(true); setGoalTarget(price); }}>{t("Turn into savings goal")} <ArrowRight size={17} /></button>
        </>}
        {page === 'Goals' && <>
          <section className="card goal-banner texture-contour reveal"><div><small>{t("BANK BALANCE LAST CHECKED")}</small><strong>{currency(data.balance.bank_balance)}</strong></div><div><small>{t("RESERVED FOR GOALS")}</small><strong>{currency(data.balance.reserved)}</strong></div><div><small>{t("AVAILABLE TO SPEND")}</small><strong>{currency(data.balance.available)}</strong></div><button className="banner-action" onClick={openBalanceDialog}>{t("Reconcile balance")} <ChevronRight size={17}/></button></section>
          {personalMode && data.balance.estimated_balance < 0 && <div className="warning-banner">Recorded expenses exceed your baseline and recorded income by {currency(-data.balance.estimated_balance)}. Verify the opening balance and imported transactions.</div>}
          {data.balance.unfunded > 0 && <div className="warning-banner">Goal allocations exceed the estimated balance by {currency(data.balance.unfunded)}. Review your virtual reservations.</div>}
          <div className="section-head"><div><h2>{t("Your savings envelopes")}</h2><p>{t("Money stays in your bank account; these are virtual reservations.")}</p></div><button className="secondary" onClick={() => setCreateGoal(true)}><Plus size={17}/> {t("New goal")}</button></div>
          <div className="goal-grid">{data.goals.map((g, i) => <section className={`card goal-card texture-${i % 2 === 0 ? 'contour' : 'rings'} reveal`} key={g.id} style={{ '--order': i + 1 } as CSSProperties}><div className="goal-title"><h2>{g.name}</h2><Pill tone="green">{t("ACTIVE")}</Pill></div><strong>{currency(g.funded)} <span>/ {currency(g.target)}</span></strong><Progress value={g.progress}/><p>{g.progress}% funded · {currency(g.allocated)} allocated</p><button className="primary" onClick={() => { setAllocateTo(g); setAllocAmount('100000'); }}><Plus size={17}/> {t("Allocate money")}</button></section>)}</div>
          <section className="card savings-streak texture-ticks reveal" style={{ '--order': 3 } as CSSProperties}><div><h2>{t("Weekly saving streak")}</h2><strong>{data.streak_weeks} consecutive weeks</strong><p>{t("Only actual recorded allocations count toward your streak. No fabricated demo history.")}</p></div><div className="week-boxes">{'MTWTFSS'.split('').map((d, i) => <span className={i < Math.min(data.streak_weeks, 7) ? 'filled' : ''} key={i}>{d}</span>)}</div></section>
        </>}
        {page === 'Investments' && investmentsEnabled && <section className="investment-setup">
          <div className="investment-intro">
            <div className="kicker">{t("INVESTMENT ACCOUNT · SETUP")}</div>
            <h2>{t("Your brokerage, on record.")}</h2>
            <p>{t("Keep track of which Indonesian securities company holds your personal brokerage account. This is a local preference, not an account connection.")}</p>
          </div>
          <section className="card investment-broker-panel reveal texture-grain" aria-labelledby="investment-broker-heading">
            <div className="investment-heading">
              <div><h2 id="investment-broker-heading">{t("Brokerage provider")}</h2>
                <p>{t("Select the securities company that holds your brokerage account.")}</p></div>
              <span className="investment-connection-status">{t("Not connected")}</span>
            </div>
            {brokerLoading && <p role="status" className="investment-form-note">{t("Loading broker choices…")}</p>}
            {brokerError && <p role="alert" className="gmail-error">{brokerError}</p>}
            {brokerCatalog && investmentAccount && <div className="investment-broker-form">
              <label htmlFor="investment-broker-select">{t("Registered securities company")}</label>
              <select id="investment-broker-select" value={brokerChoice} disabled={brokerSaving||!investmentAccount.editable}
                onChange={e=>{setBrokerChoice(e.target.value);setBrokerNotice('')}}>
                {brokerCatalog.brokers.map(b=><option key={b.code} value={b.code}>{b.name} · {b.code}</option>)}
              </select>
              {(() => {const choice=brokerCatalog.brokers.find(b=>b.code===brokerChoice);
                return choice ? <div className="investment-selection-detail">
                  <strong>{choice.legal_name}</strong>
                  <span>BEI broker code: {choice.code}</span>
                  <small>{t("Account holder: personal · Connection: none")}</small>
                </div> : null;})()}
              <button className="primary investment-save" onClick={()=>void saveBrokerChoice()}
                disabled={brokerSaving||!investmentAccount.editable||
                  (investmentAccount.selected_by_user&&investmentAccount.broker_code===brokerChoice)}>
                <Check size={16}/> {brokerSaving?'Saving…':investmentAccount.selected_by_user&&investmentAccount.broker_code===brokerChoice?'Saved':'Save brokerage'}
              </button>
              {brokerNotice && <p role="status" className="investment-saved">{brokerNotice}</p>}
              {!investmentAccount.editable && <p className="investment-form-note">{t("Switch to your personal workspace to save a broker. Demo data is isolated.")}</p>}
            </div>}
            <p className="investment-form-note">Catalogue: {brokerCatalog?.curated_as_of||'OJK/BEI reference'} · Not a live license verification. Check the current OJK directory before depositing funds.</p>
            <a href="https://ojk.go.id/id/kanal/pasar-modal/data-dan-statistik/data-perusahaan-efek/default.aspx"
              target="_blank" rel="noopener noreferrer">{t("Check official OJK directory")}</a>
          </section>
          {!investmentAccount?.selected_by_user&&<p className="investment-price-warning">
            Pilih broker untuk membuka portofolio gabungan. Kontribusi modal lama
            menentukan persentase dan tidak dihitung sebagai cash sekuritas.
          </p>}
          {investmentAccount?.selected_by_user && personalMode &&
            <InvestmentsLedgerPanel onLedgerChange={()=>{
              void api.investmentAccount().then(setInvestmentAccount)
                .catch((err:Error)=>setBrokerError(err.message));
            }}/> }
          <p className="investment-risk-note">Internal bookkeeping only. Pennyglide does not access your Ajaib account, place orders, receive funds, or establish legal ownership for participants. Check the brokerage's rules and applicable regulations before using a personal account to manage funds belonging to others.</p>
        </section>}
        {page === 'Reports' && <>
          <section className="report-export-menu" aria-label="Export formal Excel reports">
            <div>
              <div className="kicker">{t("EXPORT / FINANCIAL REPORTS")}</div>
              <h2>{t("Download ledger statements")}</h2>
              <p>{t("Professional Excel workbooks with rupiah amounts, dated entries and audit limitations. These are unaudited internal reports.")}</p>
            </div>
            <div className="report-export-actions">
              <a href="/api/reports/export.xlsx" className="primary">
                <ArrowDownToLine size={16}/> Personal finance (.xlsx)
              </a>
              {personalMode && investmentsEnabled && <a href="/api/investments/report.xlsx" className="secondary">
                <ArrowDownToLine size={16}/> Investments (.xlsx)
              </a>}
              {personalMode && <a href="/api/backup/download" className="secondary" download>
                <ArrowDownToLine size={16}/> Backup all local data (.sqlite3)
              </a>}
            </div>
            {personalMode && <p className="report-backup-warning">
              Backup includes personal transactions, investment allocations and stored Gmail
              import records. It is NOT encrypted. Keep the downloaded file private.
              Google OAuth refresh tokens stored in Windows Credential Manager are not included.
            </p>}
          </section>
          <div className="report-kpis"><button className="card reveal" onClick={() => setDrawer('cashflow')}><div className="kicker">{t("INCOME")}</div><strong>{currency(totals.income)}</strong><small>{personalMode ? 'Personal records' : 'Demo records'}</small></button><button className="card reveal" style={{ '--order': 1 } as CSSProperties} onClick={() => setDrawer('cashflow')}><div className="kicker">{t("EXPENSES")}</div><strong>{currency(totals.expense)}</strong><small>{personalMode ? 'Personal records' : 'Demo records'}</small></button><button className="card report-net texture-stack reveal" style={{ '--order': 2 } as CSSProperties} onClick={() => setDrawer('score')}><div className="kicker">{t("NET CASH FLOW")}</div><strong>{currency(totals.income - totals.expense)}</strong><small>{t("Not equal to bank account balance")}</small></button></div>
          <div className="report-main"><section className="card texture-grid reveal" style={{ '--order': 3 } as CSSProperties}><h2>{t("Income and expenses")}</h2><p>{t("Based only on transactions stored locally")}</p>{report?.months.map((m, i) => <div className="report-month" key={m.month}><strong>{m.month}</strong><div className="stacked-bar"><span className="income-bar" style={{ width: `${m.income / Math.max(m.income, m.expense, 1) * 100}%` }} /><span className="expense-bar" style={{ width: `${m.expense / Math.max(m.income, m.expense, 1) * 100}%` }} /></div><small>{currency(m.income)} in · {currency(m.expense)} out</small><span className="sr-only">Month {i + 1}</span></div>)}</section><section className="card texture-grain reveal" style={{ '--order': 4 } as CSSProperties}><h2>{t("Spending breakdown")}</h2><p>{t("Categories use your stored corrections")}</p><div className="category-list">{reportCategories.map(([name, amount]) => <div className="category-row" key={name}><div><span>{name}</span><span>{compact(amount)}</span></div><Progress value={amount / maxReportCategory * 100}/></div>)}</div></section></div>
        </>}
      </main>}
      <footer className="app-footer" aria-label={translatePair('Informasi aplikasi','Application information')}>
        <div className="app-footer-brand">
          <strong>pennyglide</strong>
          <span>{t('Local-first personal finance')}</span>
        </div>
        <p>{t('Your records stay on your device.')}</p>
        <div className="app-footer-meta">
          <span>{translatePair('Ruang kerja keuangan pribadi','Personal finance workspace')}</span>
          <span aria-hidden="true">·</span>
          <span>© {new Date().getFullYear()} PennyGlide</span>
        </div>
      </footer>
      <nav className="bottom-nav" aria-label="Mobile navigation">{visibleMobilePages.map(p => { const item = nav.find(n => n.page === p)!; return <button key={p} className={page === p ? 'selected' : ''} onClick={() => changePage(p)} aria-current={page === p ? 'page' : undefined}>{p==='Investments' ? <TrendingUp size={24} aria-hidden="true"/> :
        <img src={asset(mobileIcons[p])} alt="" width="24" height="24" />}<span>{t(item.short)}</span></button>; })}</nav>
    </div>

    {drawer !== 'none' && data && <div className="backdrop" onClick={() => setDrawer('none')}><section className="detail-drawer" role="dialog" aria-modal="true" aria-label="Finance details" onClick={e => e.stopPropagation()}><button className="close-button" onClick={() => setDrawer('none')} aria-label="Close details"><X size={20}/></button><div className="kicker">{t("PENNYGLIDE / DETAILS")}</div><h2>{drawer === 'balance' ? 'Available to spend' : drawer === 'reserved' ? 'Reserved savings' : drawer === 'score' ? 'Financial wellness' : drawer === 'sync' ? 'Data sources' : drawer === 'modules' ? 'Workspace modules' : drawer === 'cashflow' ? 'Income and expenses' : drawer === 'categories' ? 'Category breakdown' : 'Saving streak'}</h2>
      {drawer === 'balance' && <><div className="drawer-value">{currency(available)}</div><p>{t("Calculated from the recorded baseline and transactions, minus virtual goal reservations. This is not a live bank balance.")}</p><DetailRow label={data.balance.balance_mode === 'opening' ? 'Opening balance' : 'Last recorded balance'} value={currency(data.balance.bank_balance)} /><DetailRow label="Net recorded cash flow since baseline" value={currency(data.balance.net_change)} /><DetailRow label="Estimated balance before goals" value={currency(data.balance.estimated_balance)} /><DetailRow label="Allocated" value={currency(data.balance.reserved)} /><DetailRow label="Last manually entered" value={data.balance.last_verified || 'Unverified'} /><button className="primary" onClick={() => { setDrawer('none'); openBalanceDialog(); }}>{t("Reconcile actual balance")}</button></>}
      {drawer === 'reserved' && <><div className="drawer-value">{currency(data.balance.reserved)}</div><p>{t("Virtual goals reserve money within your existing balance, without transferring it.")}</p>{data.goals.map(g => <DetailRow key={g.id} label={g.name} value={currency(g.allocated)}/>)}<button className="primary" onClick={() => changePage('Goals')}>{t("View goals")}</button></>}
      {drawer === 'score' && <><div className="drawer-value">{data.score ?? '—'} / 100</div>
        <p>{data.score_disclaimer}. The first-version formula starts at 40 when eligible income is recorded and increases with the surplus-to-income ratio (capped at 100). A deficit therefore remains at 40 even when the dashboard updates.</p>
        <DetailRow label={'Recorded income · ' + monthPeriod} value={currency(data.score_details?.income ?? monthlyTotals.income)} />
        <DetailRow label="Eligible expenses · month to date" value={currency(data.score_details?.expense ?? monthlyTotals.expense)} />
        <DetailRow label="Eligible net cash flow" value={currency(data.score_details?.net ?? (monthlyTotals.income - monthlyTotals.expense))} />
        {data.score_details?.excluded_transactions ? <p>{data.score_details.excluded_transactions} explicitly categorized transfer/investment transaction(s) excluded from the wellness score. They remain in the cash ledger.</p> : null}
        <p>{data.score_details?.reason ?? 'Only recorded transactions count; pending Gmail candidates are excluded.'}</p>
      </>}
      {drawer === 'modules' && <div className="workspace-module-settings">
        <p>Enable only the modules you need. Preferences are saved in your local
          Pennyglide database, not just in this browser.</p>
        <section className="workspace-module-option" aria-label="Investment module setting">
          <div className="workspace-module-copy">
            <strong>{t("Investments")}</strong>
            <span>{t("Optional brokerage and share-lot records, investor allocations and Excel reports.")}</span>
          </div>
          <button type="button" role="switch"
            aria-label="Investments module" aria-checked={investmentsEnabled}
            className={'workspace-module-switch '+(investmentsEnabled?'is-on':'')}
            disabled={!investmentModule||investmentModuleSaving||!investmentModule.can_enable}
            onClick={()=>void updateInvestmentModule(!investmentsEnabled)}>
            {investmentModuleSaving?'Saving…':investmentsEnabled?'On':'Off'}
          </button>
        </section>
        {!investmentModule && <p role="status">{t("Loading saved module preferences…")}</p>}
        {investmentModule && !investmentModule.can_enable &&
          <p className="investment-form-note">Investments can be enabled in a personal workspace.
            Demo data is kept separate from real financial records.</p>}
        <p className="investment-form-note">When Off, Investments disappears from navigation,
          its reports and API access are disabled, and automatic market-data updates pause.
          Turning it Off does not delete your holdings, trades, participants or saved brokerage.</p>
        {investmentsEnabled && <button type="button" className="primary"
          onClick={()=>changePage('Investments')}>{t("Open Investments")} <ArrowRight size={16}/></button>}
      </div>}
      {drawer === 'sync' && <div className="gmail-drawer">
        <div className="drawer-value">{gmailStatus?.reconnect_required ? 'Gmail needs reauthorization' :
          gmailStatus?.connected ? 'Gmail authorized' : 'Gmail not linked'}</div>
        <p>{gmailStatus?.message || data.sync.message}</p>
        {gmailStatus && !gmailStatus.personal_mode && <p className="gmail-error">Real Gmail import is disabled in the demo database. Set PENNYGLIDE_DATA_MODE=personal and PENNYGLIDE_DB_PATH=data/pennyglide-personal.sqlite3 in backend-rust/.env, then restart Rust.</p>}
        <DetailRow label="Mailbox access" value="Read-only Gmail (requires your consent)" />
        <DetailRow label="Bank account access" value="None — bank balance remains manually verified" />
        <DetailRow label="Sender filter" value={gmailStatus?.senders_configured ? 'Configured locally' : 'Not configured — sync blocked'} />
        <DetailRow label="Last fully completed scan" value={gmailStatus?.last_sync ? new Date(gmailStatus.last_sync).toLocaleString() : 'Never'} />
        <DetailRow label="Last scan attempt" value={gmailStatus?.last_attempt ? new Date(gmailStatus.last_attempt).toLocaleString() : 'None'} />
        <DetailRow label="Upcoming automatic scan window" value={gmailStatus?.catchup_next_window_days ?
          String(gmailStatus.catchup_next_window_days)+' days with overlap' : 'Waiting for local data'} />
        {gmailStatus?.backfill_progress && <>
          <DetailRow label="Offline Gmail recovery" value={
            gmailStatus.backfill_progress.state==='needs_attention'
              ? 'Needs attention' : 'In progress'} />
          <DetailRow label="Backfill completed windows" value={String(gmailStatus.backfill_progress.completed_windows)} />
          <DetailRow label="Backfill remaining windows" value={String(gmailStatus.backfill_progress.pending_windows)} />
          {gmailStatus.backfill_progress.split_windows>0 && <p className="gmail-help">
            Dense periods are being divided into smaller time windows. Already-seen Gmail messages are deduplicated.
          </p>}
          {gmailStatus.backfill_progress.blocked_windows>0 && <p className="gmail-error" role="status">
            Some high-volume time windows could not be divided further. The scan checkpoint has NOT advanced.
            Use official bank records to reconcile missing transactions.
          </p>}
        </>}
        <DetailRow label="Pending review" value={String(gmailStatus?.pending ?? 0)} />
        {gmailStatus?.last_scan_truncated && <p className="gmail-error" role="status">
          Gmail scan coverage is incomplete. Automatic history recovery continues using smaller
          windows where possible; the last fully completed checkpoint is unchanged.
        </p>}
        {gmailStatus?.history_gap_uncovered && <p className="gmail-error" role="status">
          An offline period exceeded the 365-day automated history limit. Older messages may be missing;
          do not treat this ledger as a complete bank statement.
        </p>}
        {gmailStatus?.initial_coverage_notice && <p className="gmail-help">
          Initial Gmail scan covers the last 90 days by default. Earlier email history is not guaranteed.
        </p>}
        <DetailRow label="Last recorded Gmail transaction" value={gmailStatus?.last_recorded_gmail_transaction ?? 'None recorded'} />
        {gmailStatus?.import_inactive_30_days && <p className="gmail-help">
          No confirmed Gmail transaction dated within the last 30 days. This is an activity warning, not a token expiration or proof of no bank transactions.
        </p>}
        {!gmailStatus?.configured && <p className="gmail-help">Place your Google Web Application OAuth JSON at backend-rust/config/google-oauth-client.json and restart Rust. Never commit credentials to Git.</p>}
        {gmailStatus?.configured && !gmailStatus.connected && <button className="primary" disabled={gmailBusy} onClick={() => void gmailConnect()}>{gmailStatus.reconnect_required ? 'Reconnect Gmail' : 'Connect Gmail with Google OAuth'} <ArrowRight size={16}/></button>}
        {gmailStatus?.connected && <>
          <div className="gmail-actions">
            <button className="primary" disabled={gmailBusy || !gmailStatus.senders_configured || !gmailStatus.personal_mode} onClick={() => void gmailSync()}>{t("Scan Gmail now")} <RefreshCw size={16}/></button>
            <button className="secondary" disabled={gmailBusy || !gmailStatus.senders_configured || !gmailStatus.personal_mode} onClick={() => void gmailSync(7)}>{t("Reprocess last 7 days")}</button>
            <button className="secondary" disabled={gmailBusy || !gmailStatus.senders_configured || !gmailStatus.personal_mode} onClick={() => void gmailSync(30)}>{t("Reprocess last 30 days")}</button>
            <button className="secondary" disabled={gmailBusy} onClick={() => void gmailDisconnect()}>{t("Disconnect Gmail")}</button>
          </div>
          {!gmailStatus.senders_configured && <p className="gmail-help">Add the actual bank sender address(es) to PENNYGLIDE_GMAIL_SENDERS in backend-rust/.env and restart Rust. Never guess a sender domain.</p>}
        </>}
        {gmailStatus?.last_error && <p className="gmail-error">{gmailStatus.last_error}</p>}
        {gmailScanSummary && <section className="gmail-scan-details" aria-label="Last Gmail scan diagnostics" aria-live="polite">
          <h3>{t("Last scan diagnostics")}</h3>
          <p className="gmail-help">{gmailScanSummary.scanned} scanned · {gmailScanSummary.skipped} skipped · {gmailScanSummary.pending_added} new candidates ({gmailScanSummary.income_candidates_added ?? 0} income, {gmailScanSummary.expense_candidates_added ?? 0} expense). These are parser outcomes, not verified transactions.</p>
          {Object.entries(gmailScanSummary.diagnostics ?? {}).sort((a,b) => b[1]-a[1]).map(([reason,count]) =>
            <div className="gmail-diagnostic-row" key={reason}>
              <span>{gmailDiagnosticLabels[reason] ?? 'Other unrecognized format'}</span>
              <strong>{count}</strong>
            </div>
          )}
          {gmailScanSummary.skipped > 0 && <p className="gmail-help">{t("A skipped email may still be a real transaction. No bank balance or report is updated automatically.")}</p>}
        </section>}
        <h3 className="gmail-subheading">{t("Email candidates — confirm before recording")}</h3>
        <p className="gmail-help">{t("Candidates are not verified bank transactions. Reports only update after confirmation.")}</p>
        <div className="gmail-candidates">
          {gmailCandidates.map(renderGmailCandidate)}
          {gmailCandidates.length===0 && <p className="gmail-help">{t("No pending Gmail candidates.")}</p>}
        </div>
      </div>}
      {drawer === 'cashflow' && <><div className="drawer-value">{currency(totals.income - totals.expense)}</div><p>{t("Recorded net cash flow. This is not the same as your latest bank balance.")}</p><DetailRow label="Income" value={currency(totals.income)}/><DetailRow label="Expenses" value={currency(totals.expense)}/><button className="primary" onClick={() => changePage('Reports')}>{t("View reports")}</button></>}
      {drawer === 'categories' && <><p>{t("Payment method is different from spending category.")}</p>{spendCategories.map(([name, amount]) => <DetailRow key={name} label={name} value={currency(amount)}/>)}<button className="primary" onClick={() => changePage('Transactions')}>{t("Review transactions")}</button></>}
      {drawer === 'streak' && <><div className="drawer-value">{data.streak_weeks} weeks</div><p>{t("Streaks count recorded allocation weeks; no past activity is invented.")}</p><button className="primary" onClick={() => changePage('Goals')}>{t("View goals")}</button></>}
      </section></div>}

    {review && <Modal title="Review transaction" onClose={() => setReview(null)}><div className="modal-highlight"><strong>{review.merchant}</strong><span>{review.method} · {review.date}</span><h2>−{currency(review.amount)}</h2></div><label>{t("Category")}<select value={category} onChange={e => setCategory(e.target.value)}><option value="" disabled>{t("Select a category")}</option>{categoryOptions.map(c => <option key={c}>{c}</option>)}</select></label><label className="checkbox-row"><input type="checkbox" checked={remember} onChange={e => setRemember(e.target.checked)}/> {t("Remember this recipient for future transactions")}</label><p className="form-note">{t("A recipient can represent more than one purpose. You can edit this rule later.")}</p><button disabled={busy || !category} className="primary wide" onClick={() => void perform(() => api.correctCategory(review.id, category, remember), remember ? 'Category and merchant rule saved.' : 'Category saved for this transaction.', () => setReview(null))}>{t("Save category")} <Check size={16}/></button></Modal>}
    {allocateTo && <Modal title={`Allocate to ${allocateTo.name}`} onClose={() => setAllocateTo(null)}><div className="modal-highlight"><span>{t("Available to spend")}</span><h2>{currency(available)}</h2><small>{t("Allocation is virtual. Your bank balance remains unchanged.")}</small></div><label>{t("Allocation amount (IDR)")}<input type="number" min="1" max={available} value={allocAmount} onChange={e => setAllocAmount(e.target.value)} /></label><p className="form-note">After allocation: {currency(Math.max(0, available - Number(allocAmount || 0)))} available.</p><button disabled={busy || Number(allocAmount) <= 0 || Number(allocAmount) > available} className="primary wide" onClick={() => void perform(() => api.allocate(allocateTo.id, Number(allocAmount)), 'Virtual goal allocation recorded.', () => setAllocateTo(null))}>{t("Confirm allocation")} <ArrowRight size={16}/></button></Modal>}
    {incomeOpen && <Modal title="Add manual income" onClose={() => !busy && setIncomeOpen(false)}>
      <p>{t("Record income only after money was actually received. Transfers between your own accounts aren't new income.")}</p>
      <label>Date
        <input type="date" value={incomeDate} max={todayLocal()} onChange={e=>setIncomeDate(e.target.value)} />
      </label>
      <label>Source / payer
        <input value={incomeSource} maxLength={100} placeholder="e.g. Salary, freelance client" onChange={e=>setIncomeSource(e.target.value)}/>
      </label>
      <label>Amount (IDR)
        <input type="number" min="1" max="1000000000000" step="1" inputMode="numeric"
          value={incomeAmount} placeholder="e.g. 1500000" onChange={e=>setIncomeAmount(e.target.value)}/>
      </label>
      <label>Note (optional)
        <input value={incomeNote} maxLength={250} placeholder="Payment details" onChange={e=>setIncomeNote(e.target.value)}/>
      </label>
      <p className="form-note">{t("This creates a confirmed local Income transaction. It increases the estimated balance using your opening balance or reconciliation checkpoint; it does not modify your bank account.")}</p>
      <button className="primary wide" disabled={busy || !incomeDate || !incomeSource.trim() ||
        incomeSource.trim().length < 2 || !Number.isSafeInteger(Number(incomeAmount)) ||
        Number(incomeAmount) <= 0 || Number(incomeAmount) > 1_000_000_000_000}
        onClick={() => void perform(
          () => api.manualIncome({date:incomeDate,source:incomeSource.trim(),amount:Number(incomeAmount),note:incomeNote.trim()}),
          'Manual income recorded. Cash flow and available balance have been updated.',
          () => setIncomeOpen(false)
        )}><Plus size={16}/> {t("Save income")}</button>
    </Modal>}
    {createGoal && <Modal title="Create a savings goal" onClose={() => setCreateGoal(false)}><label>{t("Goal name")}<input value={goalName} placeholder="e.g. New camera" onChange={e => setGoalName(e.target.value)}/></label><label>{t("Target amount (IDR)")}<input type="number" min="1" value={goalTarget} onChange={e => setGoalTarget(e.target.value)}/></label><p className="form-note">{t("Creating a goal doesn't move money from your bank.")}</p><button disabled={busy || goalName.trim().length < 2 || Number(goalTarget) <= 0} className="primary wide" onClick={() => void perform(() => api.createGoal(goalName, Number(goalTarget)), 'New goal created.', () => { setCreateGoal(false); setGoalName(''); })}>{t("Create goal")}</button></Modal>}
    {reconcile && <Modal title="Update balance baseline" onClose={() => setReconcile(false)}>
      <p>{t("Choose whether this is an opening balance before recorded transactions, or a current bank balance already reflecting earlier transactions. Pennyglide does not connect to your bank account.")}</p>
      <label>Balance type
        <select value={balanceMode} onChange={e => setBalanceMode(e.target.value as 'opening' | 'current')}>
          <option value="current">{t("Current bank balance (reconcile)")}</option>
          <option value="opening">{t("Opening balance (before recorded transactions)")}</option>
        </select>
      </label>
      <p className="form-note">{balanceMode === 'opening'
        ? 'Adds all recorded income and subtracts all recorded expenses from this starting amount.'
        : 'Sets a fresh current-balance checkpoint. Older dated transactions are not subtracted again; same-day backfills may need another bank check.'}</p>
      <label>{t("Amount (IDR)")}<input type="number" min="0" value={bankBalance} onChange={e => setBankBalance(e.target.value)}/></label>
      <button disabled={busy || bankBalance.trim() === '' || !Number.isInteger(Number(bankBalance)) || Number(bankBalance) < 0 || Number(bankBalance) > 1_000_000_000_000} className="primary wide" onClick={() => void perform(
        () => api.reconcile(Number(bankBalance),balanceMode),
        'Balance baseline saved. Available to spend recalculated from recorded transactions.',
        () => setReconcile(false)
      )}>{t("Save balance baseline")} <Check size={16}/></button>
    </Modal>}
  </div>;
}

function DetailRow({ label, value }: { label: string; value: string }) { return <div className="detail-row"><span>{label}</span><strong>{value}</strong></div>; }
function Modal({ title, children, onClose }: { title: string; children: ReactNode; onClose: () => void }) {
  return <div className="backdrop modal-backdrop" onClick={onClose}><section className="modal" role="dialog" aria-modal="true" aria-label={title} onClick={e => e.stopPropagation()}><button className="close-button" onClick={onClose} aria-label="Close"><X size={20}/></button><h2>{title}</h2>{children}</section></div>;
}
