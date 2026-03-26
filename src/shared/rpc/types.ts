export interface RpcMethod<TParams = void, TResult = void> {
  params: TParams
  result: TResult
}

type RpcClientMethod<TMethod> = TMethod extends RpcMethod<infer TParams, infer TResult>
  ? [TParams] extends [void]
      ? () => Promise<TResult>
      : (params: TParams) => Promise<TResult>
  : never

export type RpcClient<TSchema> = {
  [TNamespace in keyof TSchema]: {
    [TMethod in keyof TSchema[TNamespace]]: RpcClientMethod<TSchema[TNamespace][TMethod]>
  }
}
