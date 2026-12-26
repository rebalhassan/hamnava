begin;
select plan(36);

insert into auth.users (id, email, email_confirmed_at, aud, role) values
  ('11111111-1111-1111-1111-111111111111', 'A.B@gmail.com', now(), 'authenticated', 'authenticated'),
  ('22222222-2222-2222-2222-222222222222', 'unverified@example.com', null, 'authenticated', 'authenticated'),
  ('33333333-3333-3333-3333-333333333333', 'ab+2@gmail.com', now(), 'authenticated', 'authenticated'),
  ('44444444-4444-4444-4444-444444444444', 'voice@example.com', now(), 'authenticated', 'authenticated');

select is(public.credits_email_key('A.B+x@Gmail.com'), 'ab@gmail.com', 'gmail dots and tags fold');
select is(public.credits_email_key('a+x@Example.com'), 'a@example.com', 'plus tags fold on any domain');

-- As user A (a client).
set local role authenticated;
set local request.jwt.claims = '{"sub":"11111111-1111-1111-1111-111111111111","role":"authenticated"}';
select is(public.activate_credits(), 2000000::bigint, 'first activation grants $2');
select is(public.activate_credits(), 2000000::bigint, 'activation is idempotent');
select throws_ok($$ update public.credit_accounts set balance_micros = 9999999 $$, '42501', null, 'client cannot write balance');
select throws_ok($$ insert into public.credit_grants values ('x@y.z', gen_random_uuid(), 1, now()) $$, '42501', null, 'client cannot write grants');
select throws_ok($$ select public.reserve_credits('11111111-1111-1111-1111-111111111111', 1) $$, '42501', null, 'client cannot reserve');
select throws_ok($$ select public.settle_credits(gen_random_uuid(), 0, 0, 0) $$, '42501', null, 'client cannot settle');
select results_eq($$ select balance_micros from public.credit_accounts $$, $$ values (2000000::bigint) $$, 'client sees only its own balance');

set local request.jwt.claims = '{"sub":"22222222-2222-2222-2222-222222222222","role":"authenticated"}';
select throws_ok($$ select public.activate_credits() $$, 'P0001', 'email_not_verified', 'unverified email gets nothing');

set local request.jwt.claims = '{"sub":"33333333-3333-3333-3333-333333333333","role":"authenticated"}';
select is(public.activate_credits(), 0::bigint, 'an alias of a granted email gets no second grant');

set local request.jwt.claims = '{"sub":"44444444-4444-4444-4444-444444444444","role":"authenticated"}';
select is(public.activate_credits(), 2000000::bigint, 'a second person gets their own $2');
reset role;

select hasnt_table('public', 'credit_consents', 'no consent table');
select hasnt_function('public', 'accept_credits', 'no disclosure acceptance');

-- As the proxy (service role).
create temp table r1 as select public.reserve_credits('11111111-1111-1111-1111-111111111111', 1600000) as id;
select throws_ok($$ select public.reserve_credits('11111111-1111-1111-1111-111111111111', 800000) $$, 'P0001', 'insufficient_credits', 'cannot reserve more than the balance');
select is((select balance_micros from public.credit_accounts where user_id = '11111111-1111-1111-1111-111111111111'), 400000::bigint, 'reservation is held');
select is(public.settle_credits((select id from r1), 600000, 10, 10), 1400000::bigint, 'settle refunds the unused part');
select is(public.settle_credits((select id from r1), 0, 0, 0), null::bigint, 'second settle is a no-op');

create temp table r2 as select public.reserve_credits('11111111-1111-1111-1111-111111111111', 400000) as id;
select is(public.settle_credits((select id from r2), 999999999, 1, 1), 1000000::bigint, 'charge is capped at the reservation');
select is((select kind from public.credit_reservations where id = (select id from r2)), 'chat', 'reservations default to chat');

insert into public.credit_reservations (user_id, reserved_micros, charged_micros, settled_at)
  select '11111111-1111-1111-1111-111111111111', 1, 1, now() from generate_series(1, 20);
select throws_ok($$ select public.reserve_credits('11111111-1111-1111-1111-111111111111', 1) $$, 'P0001', 'rate_limited', 'chat rate limit per minute');

select throws_ok($$ select public.reserve_credits('22222222-2222-2222-2222-222222222222', 1) $$, 'P0001', 'not_activated', 'no account, no reservation');
select throws_ok($$ select public.reserve_credits('11111111-1111-1111-1111-111111111111', 1, 'image') $$, 'P0001', 'invalid_kind', 'unknown kind rejected');
select throws_ok($$ select public.reserve_credits('11111111-1111-1111-1111-111111111111', 0) $$, 'P0001', 'invalid_amount', 'zero reservation rejected');
select throws_ok($$ select public.reserve_credits('11111111-1111-1111-1111-111111111111', null) $$, 'P0001', 'invalid_amount', 'null reservation rejected');
select throws_ok($$ update public.credit_accounts set balance_micros = -1 $$, '23514', null, 'database enforces non-negative balances');
-- Two holds that were never settled: they block while they could still be
-- running, then stop counting. Their credits are not given back.
update public.credit_accounts set balance_micros = 100 where user_id = '33333333-3333-3333-3333-333333333333';
insert into public.credit_reservations (user_id, reserved_micros, created_at)
  select '33333333-3333-3333-3333-333333333333', 1, now() - interval '14 minutes' from generate_series(1, 2);
select throws_ok($$ select public.reserve_credits('33333333-3333-3333-3333-333333333333', 1) $$, 'P0001', 'too_many_open', 'recent unsettled reservations count');
update public.credit_reservations set created_at = now() - interval '16 minutes' where user_id = '33333333-3333-3333-3333-333333333333';
select lives_ok($$ select public.reserve_credits('33333333-3333-3333-3333-333333333333', 1) $$, 'abandoned reservations do not lock the user out');
select is((select balance_micros from public.credit_accounts where user_id = '33333333-3333-3333-3333-333333333333'), 99::bigint, 'abandoned reservations are not refunded');

-- Voice limits are counted separately from chat: one reply holds a chat
-- reservation while two voice segments synthesize in parallel.
select lives_ok($$ select public.reserve_credits('44444444-4444-4444-4444-444444444444', 1, 'chat'),
  public.reserve_credits('44444444-4444-4444-4444-444444444444', 1, 'voice'),
  public.reserve_credits('44444444-4444-4444-4444-444444444444', 1, 'voice') $$, 'voice does not count against the chat cap');
select throws_ok($$ select public.reserve_credits('44444444-4444-4444-4444-444444444444', 1, 'voice') $$, 'P0001', 'too_many_open', 'third open voice refused');
create temp table v1 as select id from public.credit_reservations
  where user_id = '44444444-4444-4444-4444-444444444444' and kind = 'voice' limit 1;
select ok(public.settle_credits((select id from v1), 1, 0, 0, 37) is not null, 'voice settle succeeds');
select is((select characters from public.credit_reservations where id = (select id from v1)), 37, 'voice settle stores characters');

delete from public.credit_reservations where user_id = '44444444-4444-4444-4444-444444444444';
insert into public.credit_reservations (user_id, reserved_micros, charged_micros, settled_at, kind)
  select '44444444-4444-4444-4444-444444444444', 1, 1, now(), 'voice' from generate_series(1, 59);
select lives_ok($$ select public.reserve_credits('44444444-4444-4444-4444-444444444444', 1, 'voice') $$, '60th voice request in a minute is allowed');
select throws_ok($$ select public.reserve_credits('44444444-4444-4444-4444-444444444444', 1, 'voice') $$, 'P0001', 'rate_limited', 'voice rate limit is 60 per minute');

set local role anon;
select throws_ok($$ select public.activate_credits() $$, '42501', null, 'anonymous clients cannot activate');
reset role;

select * from finish();
rollback;
