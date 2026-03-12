import React, { useEffect, useRef, useState } from 'react';
import { useAppStore } from '../store';
import type { LogEntry } from '../store';

const levelColors: Record<LogEntry['level'], string> = {
  info: 'var(--text-secondary)',
  warn: 'var(--warning)',
  error: 'var(--danger)',
  success: 'var(--success)',
};

const levelIcons: Record<LogEntry['level'], string> = {
  info: '\u2022',
  warn: '\u25B2',
  error: '\u2716',
  success: '\u2714',
};

export function EventLog() {
  const eventLog = useAppStore((s) => s.eventLog);
  const clearLog = useAppStore((s) => s.clearLog);
  const [collapsed, setCollapsed] = useState(false);
  const scrollRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (scrollRef.current) {
      scrollRef.current.scrollTop = scrollRef.current.scrollHeight;
    }
  }, [eventLog]);

  return (
    <div className={`event-log ${collapsed ? 'collapsed' : ''}`}>
      <div className="event-log-header" onClick={() => setCollapsed(!collapsed)}>
        <span className="event-log-title">
          {collapsed ? '\u25B6' : '\u25BC'} Event Log
          <span className="event-log-count">{eventLog.length}</span>
        </span>
        {!collapsed && (
          <button className="event-log-clear" onClick={(e) => { e.stopPropagation(); clearLog(); }}>
            Clear
          </button>
        )}
      </div>
      {!collapsed && (
        <div className="event-log-body" ref={scrollRef}>
          {eventLog.length === 0 ? (
            <div className="event-log-empty">Waiting for events...</div>
          ) : (
            eventLog.map((entry) => (
              <div key={entry.id} className="event-log-entry">
                <span className="event-log-time">{entry.time}</span>
                <span className="event-log-icon" style={{ color: levelColors[entry.level] }}>
                  {levelIcons[entry.level]}
                </span>
                <span className="event-log-msg" style={{ color: entry.level === 'info' ? 'var(--text-primary)' : levelColors[entry.level] }}>
                  {entry.message}
                </span>
              </div>
            ))
          )}
        </div>
      )}
    </div>
  );
}
