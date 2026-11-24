const STATUS_LABELS: Record<string, string> = {
  available: 'доступен',
  reserved: 'зарезервирован',
  used: 'использован',
  dead: 'недоступен',
  online: 'онлайн',
  offline: 'офлайн',
  disabled: 'отключён',
  in_progress: 'в работе',
  completed: 'завершено',
  failed: 'ошибка',
  expired: 'истёк',
  cancelled: 'отменено'
};

export function statusLabel(status: string): string {
  return STATUS_LABELS[status] ?? status;
}

export function contentKindLabel(kind: string): string {
  if (kind === 'text+image') return 'текст + фото';
  if (kind === 'text+video') return 'текст + видео';
  if (kind === 'image') return 'фото';
  if (kind === 'video') return 'видео';
  return 'текст';
}

export function formatDate(value?: string | null, fallback = '—'): string {
  return value ? new Date(value).toLocaleString('ru-RU') : fallback;
}
