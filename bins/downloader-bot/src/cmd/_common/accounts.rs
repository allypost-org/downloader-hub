use app_database::entity::accounts::{AccountPlace, AccountPlaceRef, AccountUser, AccountUserRef};

pub struct UserSnapshot {
    pub user: AccountUser,
    pub reference: AccountUserRef,
}

pub struct PlaceSnapshot {
    pub place: AccountPlace,
    pub reference: AccountPlaceRef,
}

pub struct PlacesSnapshot {
    pub places: Vec<AccountPlace>,
    pub reference: AccountPlaceRef,
}

pub struct MessageAccounts {
    pub user: Option<UserSnapshot>,
    pub places: Vec<AccountPlace>,
    pub reference: Option<AccountPlaceRef>,
}
