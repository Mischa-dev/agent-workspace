-- AWD-382: questions, approvals and work handed in belong to Messages, where
-- they are answered, so they work in a workspace that has Runs off. Only the
-- module each permission is listed under moves; who holds it doesn't change.
UPDATE permission_catalogue
SET module = 'messages'
WHERE key IN ('requests.raise', 'requests.answer', 'requests.answer_sensitive');
