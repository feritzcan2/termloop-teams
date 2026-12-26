import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import type { WorkflowAssistantDto, WorkflowAssistantMessageDto, WorkflowAssistantTurnDto } from "@termloop/contract/current";
import { COUNTING, countingNow } from "../model/change-history.js";
import { messageAuthor, proposalStanding, turnFailure, turnNeedsGitHub, turnNeedsRuntimes, turnRuns } from "../model/assistant-model.js";
import { cleanLine, cleanText } from "../model/untrusted.js";
import { routeHref } from "../state/route.js";
import { MESSAGE_MAX_BYTES } from "../state/workflow.js";
import { Glyph } from "./icons.js";
import { Elapsed, type Loaded } from "./parts.js";

/** The message being written. Null for someone who may only read. */
export type Composer = Readonly<{
  text: string;
  /** What the message is about, as its name. */
  subject: string | null;
  /** Counts up when the box should take the focus. */
  focus: number;
  disabled: boolean;
  onText: (text: string) => void;
  onExample: (text: string) => void;
  onDropSubject: () => void;
  agentAccess?: { controls: ReactNode; request: string } | null;
  onSend: (message: string) => void;
  onCancel: (turnId: string) => void;
  onSendAgain: (message: WorkflowAssistantMessageDto) => void;
  onClear: () => void;
}>;

/** Where a workflow is changed: one line to write in, and above it, while it
    is open, the conversation. */
export function AssistantChat(props: {
  conversation: Loaded<WorkflowAssistantDto>; composer: Composer | null; examples: readonly string[]; error: string | null; now: number;
  onReview: () => void;
  open: boolean; onOpen: (open: boolean) => void;
}) {
  const { conversation, composer, now, open, onOpen } = props;
  const assistant = conversation.kind === "ready" ? conversation.value : null;
  const messages = assistant?.messages ?? [];
  const running = turnRuns(assistant?.turn);
  const log = useRef<HTMLDivElement>(null);
  const toggle = useRef<HTMLButtonElement>(null);
  const id = useId();
  const [expanded, setExpanded] = useState(false);
  const [search, setSearch] = useState<string | null>(null);
  const [confirmClear, setConfirmClear] = useState(false);
  const [away, setAway] = useState(false);
  const panel = useRef<HTMLDivElement>(null);
  const query = search?.trim().toLowerCase();
  const visible = query ? messages.filter(message => [
    cleanText(message.text, 9000), messageAuthor(message), cleanLine(message.subject?.name, 120),
  ].some(text => text.toLowerCase().includes(query))) : messages;
  const latest = () => {
    const current = log.current;
    if (current) current.scrollTop = current.scrollHeight;
    setAway(false);
  };
  const close = () => {
    onOpen(false);
    toggle.current?.focus();
  };
  useEffect(() => {
    if (!open) {
      setSearch(null);
      setConfirmClear(false);
      setAway(false);
    }
  }, [open]);
  useEffect(() => {
    if (running) setConfirmClear(false);
  }, [running]);
  // Keep the header reachable even above a multi-line draft or a proposal.
  useLayoutEffect(() => {
    const element = panel.current;
    const footer = element?.closest(".workflow-foot");
    if (!element || !footer) return;
    const measure = () => {
      element.style.setProperty("--chat-room", Math.max(130, footer.getBoundingClientRect().top - 20) + "px");
    };
    measure();
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(measure);
    observer?.observe(footer);
    window.addEventListener("resize", measure);
    window.addEventListener("scroll", measure);
    return () => {
      observer?.disconnect();
      window.removeEventListener("resize", measure);
      window.removeEventListener("scroll", measure);
    };
  }, [open]);
  useLayoutEffect(() => {
    if (open && !away && !query && log.current) log.current.scrollTop = log.current.scrollHeight;
  }, [open, messages.at(-1)?.id, assistant?.turn?.state, expanded, away, query]);
  const turn = assistant?.turn ? <Turn turn={assistant.turn} message={messages.find((message) => message.id === assistant.turn!.messageId)} composer={composer} /> : null;
  return <section className="chat" aria-label="Assistant"
    onKeyDown={event => {
      if (event.key !== "Escape" || !open || event.defaultPrevented) return;
      event.preventDefault();
      if (confirmClear) setConfirmClear(false);
      else if (search !== null) setSearch(null);
      else close();
    }}>
    {open ? <div id={id} ref={panel} className="chat-panel" data-expanded={expanded}>
      <header>
        <span className="chat-mark"><Glyph name="agent" /></span>
        <h3>Workflow assistant</h3>
        {messages.length ? <button type="button" className="button quiet small" aria-pressed={search !== null}
          onClick={() => { setSearch(search === null ? "" : null); setAway(false); }}>Search</button> : null}
        {composer && messages.length && !running ? <button type="button" className="button quiet small" disabled={composer.disabled}
          aria-expanded={confirmClear} onClick={() => setConfirmClear(!confirmClear)}>Clear</button> : null}
        <button type="button" className="icon-button" aria-label={expanded ? "Compact conversation" : "Expand conversation"}
          aria-pressed={expanded} onClick={() => setExpanded(!expanded)}>{expanded ? "↙" : "↗"}</button>
        <button type="button" className="icon-button" aria-label="Close the conversation" onClick={close}><Glyph name="close" /></button>
      </header>
      {confirmClear && composer && !running ? <div className="chat-confirm">
        <span>Clear this conversation for everyone?</span>
        <button type="button" className="button small quiet" onClick={() => setConfirmClear(false)}>Keep</button>
        <button type="button" className="button small" disabled={composer.disabled} onClick={() => {
          setConfirmClear(false); setSearch(null); composer.onClear();
        }}>Clear conversation</button>
      </div> : null}
      {search !== null ? <div className="chat-search">
        <input type="search" autoFocus aria-label="Search conversation" placeholder="Search messages, people or steps"
          value={search} onChange={event => { setSearch(event.target.value); setAway(false); if (log.current) log.current.scrollTop = 0; }} />
        <span role="status">{visible.length} of {messages.length}</span>
      </div> : null}
      <div className="chat-thread">
        <div className="chat-log" ref={log} role="log" aria-label="Conversation" tabIndex={0}
          onScroll={event => {
            const el = event.currentTarget;
            setAway(el.scrollHeight - el.scrollTop - el.clientHeight > 40);
          }}>
          {conversation.kind === "loading" ? <p className="quiet">Loading…</p> : null}
          {assistant && !messages.length ? composer
            ? <div className="chat-start">
              <h4>What should your workflow do?</h4>
              <p>Start with an example or write your own request. Review the proposal before applying it.</p>
              <ul>{props.examples.map(example => <li key={example}><button type="button" onClick={() => composer.onExample(example)}>{example}</button></li>)}</ul>
            </div>
            : <p className="quiet">Nobody has asked for a change yet.</p> : null}
          {query && !visible.length ? <p className="quiet">No matching messages.</p> : null}
          {visible.map(message => <Message key={message.id} message={message} assistant={assistant!} now={now}
            onReview={props.onReview} onInsert={composer ? () => composer.onExample(cleanText(message.text, 9000)) : null} />)}
        </div>
        {away && !query ? <button type="button" className="button small chat-latest" onClick={latest}>↓ Latest</button> : null}
      </div>
      {turn}
    </div> : turn}
    {conversation.kind === "failed" ? <p className="access-error" role="alert">{conversation.message}</p> : null}
    <div className="chat-line">
      <button ref={toggle} type="button" className="button chat-toggle" data-count={messages.length || undefined} aria-expanded={open} aria-controls={open ? id : undefined} onClick={() => onOpen(!open)}><Glyph name="agent" />{messages.length ? "Conversation" : composer ? "Examples" : "Conversation"}</button>
      {composer ? <ChatBox workflow composer={composer} running={running} error={props.error} placeholder="Ask the assistant to change your workflow…" hint="Everyone on this server can read it" /> : <p className="chat-viewer">Only an admin can ask for changes.</p>}
    </div>
  </section>;
}

function Message(props: { onReview: () => void; onInsert: (() => void) | null; message: WorkflowAssistantMessageDto; assistant: WorkflowAssistantDto; now: number }) {
  const { message, assistant } = props;
  const [copied, setCopied] = useState<"Copy" | "Copied" | "Copy failed">("Copy");
  useEffect(() => {
    if (copied === "Copy") return;
    const timer = setTimeout(() => setCopied("Copy"), 2000);
    return () => clearTimeout(timer);
  }, [copied]);
  const proposal = message.proposalId && assistant.proposal?.id === message.proposalId ? assistant.proposal : null;
  return <ChatMessage message={message} now={props.now} about={message.subject ? cleanLine(message.subject.name, 120) : null}>
    {proposal ? <p className="message-proposal" data-state={proposal.state}><strong>{cleanLine(proposal.title, 200)}</strong><span>{proposalStanding(proposal)}</span>
      {proposal.state === "open" ? <button type="button" className="link-button" onClick={props.onReview}>Review changes →</button> : null}</p>
      : message.proposalId ? <p className="message-proposal"><span>Earlier proposal, replaced</span></p> : null}
    <div className="message-tools">
      <button type="button" className="link-button" aria-live="polite" onClick={async () => {
        try { await navigator.clipboard.writeText(cleanText(message.text, 9000)); setCopied("Copied"); }
        catch { setCopied("Copy failed"); }
      }}>{copied}</button>
      {message.author === "admin" && props.onInsert ? <button type="button" className="link-button" onClick={props.onInsert}>Add to draft</button> : null}
    </div>
  </ChatMessage>;
}

/** One message of a conversation with an assistant, and below it what came
    with it. */
export function ChatMessage(props: { message: Pick<WorkflowAssistantMessageDto, "author" | "actor" | "text" | "sentAtEpochMs">; about?: string | null; now: number; children?: ReactNode }) {
  const { message } = props;
  return <article className={`message from-${message.author}`}>
    <p className="message-head"><strong>{messageAuthor(message)}</strong><Elapsed since={message.sentAtEpochMs} now={props.now} /></p>
    {props.about ? <p className="message-about">About {props.about}</p> : null}
    <p className="message-text">{cleanText(message.text, 9_000)}</p>
    {props.children}
  </article>;
}

function Turn(props: { turn: WorkflowAssistantTurnDto; message: WorkflowAssistantMessageDto | undefined; composer: Composer | null }) {
  const { turn, message, composer } = props;
  const works = countingNow(turn) ? COUNTING : turn.state === "waiting" ? WAITS_FOR_AGENTS : "Reading the workflow and the repository";
  return <ChatTurn
    works={turnRuns(turn) ? works : null} failure={turnFailure(turn)} failed={turn.state === "failed"} disabled={composer?.disabled ?? true}
    help={turnNeedsRuntimes(turn) ? <SeeRuntimes /> : turnNeedsGitHub(turn) ? <a href={routeHref({ view: "github" })}>See GitHub</a> : null}
    onCancel={composer ? () => composer.onCancel(turn.id) : null} onSendAgain={composer && message ? () => composer.onSendAgain(message) : null}
  />;
}

export const WAITS_FOR_AGENTS = "Waiting: other agents are using the server";
export const SeeRuntimes = () => <a href={routeHref({ view: "teamRuntimes" })}>See Runtimes</a>;

/** The last message while it is worked on, and why it got no answer. */
export function ChatTurn(props: {
  /** What it does now; null once it ended. */ works: string | null; failure: string | null; failed: boolean; /** Where to look. */ help: ReactNode;
  disabled: boolean; /** Both null for someone who may only read. */ onCancel: (() => void) | null; onSendAgain: (() => void) | null;
}) {
  const { works, failure, failed, help, disabled, onCancel, onSendAgain } = props;
  if (works) return <div className="turn" role="status">
    <span className="spinner" aria-hidden="true" />
    <span>{works}</span>
    {onCancel ? <button type="button" className="button quiet small" disabled={disabled} onClick={onCancel}>Cancel</button> : null}
  </div>;
  if (!failure) return null;
  return <div className="turn" role={failed ? "alert" : "status"}>
    <span className={`status-dot${failed ? " failed" : ""}`} />
    <span>{failure}{help ? <> {help}</> : null}</span>
    {onSendAgain ? <button type="button" className="button quiet small" disabled={disabled} onClick={onSendAgain}>Send again</button> : null}
  </div>;
}

/** The line a message is written in. */
export function ChatBox(props: {
  workflow?: boolean;
  composer: Pick<Composer, "text" | "subject" | "focus" | "disabled" | "onText" | "onDropSubject" | "onSend" | "agentAccess">; running: boolean; error: string | null; placeholder: string; /** Who reads it. */ hint: string;
}) {
  const { composer, running } = props;
  const id = useId();
  const box = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    if (!composer.focus) return;
    // After the page took the focus for itself on a new route.
    const timer = setTimeout(() => {
      const field = box.current;
      field?.focus();
      field?.setSelectionRange(field.value.length, field.value.length);
    }, 0);
    return () => clearTimeout(timer);
  }, [composer.focus]);
  const message = [composer.text.trim(), composer.agentAccess?.request].filter(Boolean).join("\n");
  const bytes = new TextEncoder().encode(message).length;
  const over = bytes > MESSAGE_MAX_BYTES;
  const blocked = composer.disabled || running || over || !message;
  return <form className="chat-box" onSubmit={(event) => { event.preventDefault(); if (!blocked) composer.onSend(message); }}>
    {props.error ? <p className="access-error" role="alert">{props.error}</p> : null}
    {composer.subject ? <p className="chat-subject"><span>About <strong>{composer.subject}</strong></span><button type="button" className="link-button" onClick={composer.onDropSubject}>Remove</button></p> : null}
    {composer.agentAccess ? <fieldset className="agent-access" disabled={composer.disabled || running} aria-label="Agent permissions">
      {composer.agentAccess.controls}
      {composer.agentAccess.request ? <span className="quiet">{composer.agentAccess.request}</span> : null}
    </fieldset> : null}
    <label className="visually-hidden" htmlFor={id}>Message to the assistant</label>
    <div className="chat-send">
      <textarea
        id={id} ref={box} rows={1} value={composer.text} placeholder={props.placeholder} aria-invalid={over || undefined} aria-describedby={`${id}-hint`}
        onChange={(event) => composer.onText(event.target.value)}
        onKeyDown={(event) => {
          // Escape would leave the page.
          if (event.key === "Escape") { event.preventDefault(); event.currentTarget.blur(); }
          if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) { event.preventDefault(); if (!blocked) composer.onSend(message); }
        }}
      />
      <button type="submit" className="button" disabled={blocked}>Ask</button>
    </div>
    <p id={`${id}-hint`} className={`field-hint${over ? " over" : ""}`}>{over ? "This message is too long." : props.hint}
      {props.workflow ? <span className="chat-keys">{bytes >= MESSAGE_MAX_BYTES * .8 ? `${bytes} / ${MESSAGE_MAX_BYTES} bytes` : "Enter to send · Shift + Enter for a new line"}</span> : null}
    </p>
  </form>;
}
