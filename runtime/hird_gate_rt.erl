%% Copyright 2026 the Hird Authors
%% SPDX-License-Identifier: Apache-2.0 OR MIT
%%
%% An approval gate lives with its creator. Only the server holds the
%% parked calls. Handlers exchange a binary payload and an integer ticket.
-module(hird_gate_rt).
-behaviour(gen_server).

-export([new/0, ask/2, take/1, answer/3]).
-export([init/1, handle_call/3, handle_cast/2, handle_info/2]).
-export_type([gate/0]).

-opaque gate() :: pid().
-record(state, {pending = queue:new(), takers = queue:new(), taken = #{}}).

-spec new() -> gate().
new() ->
    {ok, Gate} = gen_server:start_link(?MODULE, [], []),
    Gate.

-spec ask(gate(), binary()) -> boolean().
ask(Gate, Payload) when is_binary(Payload) ->
    gen_server:call(Gate, {ask, Payload}, infinity).

-spec take(gate()) -> #{ticket := integer(), payload := binary()}.
take(Gate) ->
    gen_server:call(Gate, take, infinity).

%% Only a ticket already handed out by take/1 can be answered, once.
-spec answer(gate(), integer(), boolean()) -> boolean().
answer(Gate, Ticket, Allow) when is_integer(Ticket), is_boolean(Allow) ->
    gen_server:call(Gate, {answer, Ticket, Allow}, infinity).

init([]) ->
    process_flag(trap_exit, true),
    {ok, #state{}}.

handle_call({ask, Payload}, {Pid, _} = From, S = #state{pending = Pending}) ->
    Ask = {monitor(process, Pid), From, Payload},
    {noreply, match(S#state{pending = queue:in(Ask, Pending)})};
handle_call(take, {Pid, _} = From, S = #state{takers = Takers}) ->
    Take = {monitor(process, Pid), From},
    {noreply, match(S#state{takers = queue:in(Take, Takers)})};
handle_call({answer, Ticket, Allow}, _, S = #state{taken = Taken}) ->
    case maps:take(Ticket, Taken) of
        {{Ref, From}, Rest} ->
            demonitor(Ref, [flush]),
            gen_server:reply(From, Allow),
            {reply, true, S#state{taken = Rest}};
        error ->
            {reply, false, S}
    end.

%% Each arrival can complete at most one pair. Tickets are unique across
%% gates so a verdict cannot accidentally release a caller on another gate.
match(S = #state{pending = Pending, takers = Takers, taken = Taken}) ->
    case queue:is_empty(Pending) orelse queue:is_empty(Takers) of
        true -> S;
        false ->
            {{value, {AskRef, Asker, Payload}}, P} = queue:out(Pending),
            {{value, {TakeRef, Taker}}, T} = queue:out(Takers),
            demonitor(TakeRef, [flush]),
            Ticket = erlang:unique_integer([positive]),
            gen_server:reply(Taker, #{ticket => Ticket, payload => Payload}),
            S#state{pending = P, takers = T, taken = Taken#{Ticket => {AskRef, Asker}}}
    end.

handle_cast(_, S) -> {noreply, S}.

%% A dead waiter must not consume the next request or leave a parked call.
handle_info({'DOWN', Ref, process, _, _}, S = #state{pending = P, takers = T, taken = Taken}) ->
    Keep = fun(Entry) -> element(1, Entry) =/= Ref end,
    {noreply, S#state{
        pending = queue:filter(Keep, P),
        takers = queue:filter(Keep, T),
        taken = maps:filter(fun(_, Entry) -> Keep(Entry) end, Taken)
    }};
handle_info(_, S) -> {noreply, S}.
