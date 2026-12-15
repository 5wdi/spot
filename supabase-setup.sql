-- spot community songs. Run this once in Supabase: SQL Editor > New query > paste > Run.
--
-- Who can do what:
--   * anyone with spot.exe can upload a song; it lands in "pending", which only you can see
--   * anyone can list and play approved songs
--   * only spot with your secret key (Accept songs tab) can approve, reject or remove songs

create table if not exists public.songs (
  id uuid primary key,
  title text not null check (char_length(title) between 1 and 200),
  artist text not null check (char_length(artist) between 1 and 200),
  file text not null check (file ~ '^[0-9a-f-]{36}\.(mp3|m4a|flac|wav|ogg)$'),
  status text not null default 'pending' check (status in ('pending', 'approved')),
  created_at timestamptz not null default now()
);

alter table public.songs enable row level security;

grant select, insert on public.songs to anon;

drop policy if exists "anyone can see approved songs" on public.songs;
create policy "anyone can see approved songs" on public.songs
  for select to anon using (status = 'approved');

drop policy if exists "anyone can submit a pending song" on public.songs;
create policy "anyone can submit a pending song" on public.songs
  for insert to anon with check (status = 'pending');

-- "pending" is private (uploads waiting for you); "songs" is public (approved songs).
-- Files are limited to 25 MB and must be audio.
insert into storage.buckets (id, name, public, file_size_limit, allowed_mime_types)
values
  ('pending', 'pending', false, 26214400,
   array['audio/mpeg','audio/mp4','audio/x-m4a','audio/aac','audio/flac','audio/wav','audio/x-wav','audio/ogg']),
  ('songs', 'songs', true, 26214400,
   array['audio/mpeg','audio/mp4','audio/x-m4a','audio/aac','audio/flac','audio/wav','audio/x-wav','audio/ogg'])
on conflict (id) do nothing;

drop policy if exists "anyone can upload to pending" on storage.objects;
create policy "anyone can upload to pending" on storage.objects
  for insert to anon with check (bucket_id = 'pending');
