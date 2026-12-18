-- Telegram, review fixes (DESIGN.md section 11.17).

-- The name a chat has on Telegram right now. `title` stops following it once the user has
-- allowed the chat: the name shown when approving is the one the user saw when allowing,
-- whatever the other side calls itself later.
ALTER TABLE telegram_chats ADD COLUMN current_title TEXT;

-- When the first edit of an approval message failed (NULL while edits succeed): retries are
-- given up 48 hours after this instant, not after the creation of the message.
ALTER TABLE telegram_notices ADD COLUMN dirty_since TEXT;
