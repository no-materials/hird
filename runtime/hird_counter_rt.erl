%% Copyright 2026 the Hird Authors
%% SPDX-License-Identifier: Apache-2.0 OR MIT
%%
%% A shared signed 64-bit counter captured by tool handlers.
-module(hird_counter_rt).

-export([new/0, tally/2, compare_and_set/3]).
-export_type([counter/0]).

-opaque counter() :: atomics:atomics_ref().

%% Starts at zero.
-spec new() -> counter().
new() ->
    atomics:new(1, [{signed, true}]).

%% Returns the updated count. Adding zero reads the current value.
-spec tally(counter(), integer()) -> integer().
tally(Counter, Delta) ->
    atomics:add_get(Counter, 1, Delta).

%% Only the caller that observes Old can store New.
-spec compare_and_set(counter(), integer(), integer()) -> boolean().
compare_and_set(Counter, Old, New) ->
    atomics:compare_exchange(Counter, 1, Old, New) =:= ok.
